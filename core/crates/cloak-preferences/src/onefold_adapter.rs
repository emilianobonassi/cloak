//! Onefold host adapter for in-memory guide parsing, read-only folder import,
//! filtered external-app sharing (`plan_share` / `apply_share`), drift check, and safe removal.

use crate::model::{
    GuideSource, MAX_GUIDE_BODY_BYTES, PreferenceGuide, PreferenceItem, PreferenceScope,
    PreferenceSource, PreferenceStatus, PreferencesDocument, PreferencesError, ShareTargetApp,
};
use chrono::Utc;
use cloak_core::ai_profile::AiProfileCategory;
use cloak_core::jcs::sha256_prefixed_jcs;
use cloak_core::privacy_shield::PrivacyShield;
use onefold::config::{LoadedConfig, OverlaySpec};
use onefold::doctor::{DoctorReport, run_doctor};
use onefold::env::OnefoldEnv;
use onefold::frontmatter::parse_module_markdown;
use onefold::install::{InstallPlan, apply_install, diff_install, plan_install, uninstall};
use onefold::render::render_bundle;
use onefold::targets::resolve_targets;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

pub const SHARE_DISCLOSURE_NOTE: &str = concat!(
    "This saves a copy inside each selected app's folder. ",
    "That app may send saved copies to its own AI provider."
);

/// Parses a Cloak-only guide in memory using Onefold's strict frontmatter parser (`when`, `inline`,
/// optional `runtimes`) with zero manifest or external coding app installed.
pub fn parse_cloak_guide_markdown(
    id: impl Into<String>,
    title: impl Into<String>,
    raw_markdown: &str,
    virtual_path: &Path,
) -> Result<PreferenceGuide, PreferencesError> {
    if raw_markdown.len() > MAX_GUIDE_BODY_BYTES {
        return Err(PreferencesError::InvalidGuide(format!(
            "guide exceeds maximum size of {MAX_GUIDE_BODY_BYTES} bytes"
        )));
    }
    let parsed = parse_module_markdown(raw_markdown, virtual_path)
        .map_err(|e| PreferencesError::InvalidGuide(e.to_string()))?;
    let body = PrivacyShield::scrub_secrets(&parsed.body).0;
    let body_sha256 = sha256_prefixed(body.as_bytes());
    let mut scopes = BTreeSet::new();
    scopes.insert(PreferenceScope::OnThisDeviceCloakAgent);
    Ok(PreferenceGuide {
        id: id.into(),
        title: title.into(),
        when: parsed.frontmatter.when,
        inline_hint: parsed.frontmatter.inline,
        body,
        status: PreferenceStatus::Approved,
        enabled: true,
        scopes,
        approved_share_targets: BTreeSet::new(),
        source: GuideSource::LocalManual,
        body_sha256,
        references_excluded: false,
        updated_at: Utc::now(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedCoreFragment {
    pub index: usize,
    pub layer_label: String,
    pub source_path: String,
    pub text: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedGuideCandidate {
    pub id: String,
    pub layer_label: String,
    pub source_path: String,
    pub when: String,
    pub inline_hint: Option<String>,
    pub restricted_runtimes: Vec<String>,
    pub body: String,
    pub sha256: String,
    pub excluded_reference_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnefoldImportPreview {
    pub config_dir: String,
    pub input_sha256: String,
    pub layer_labels: Vec<String>,
    pub core_fragments: Vec<ImportedCoreFragment>,
    pub guide_candidates: Vec<ImportedGuideCandidate>,
    pub excluded_references_count: usize,
    pub warnings: Vec<String>,
}

fn reject_unsafe_overlay_spec(spec: &OverlaySpec) -> Result<(), PreferencesError> {
    let raw = match spec {
        OverlaySpec::Path(p) => p.as_str(),
        OverlaySpec::Detailed(t) => t.path.as_str(),
    };
    let trimmed = raw.trim();
    let has_unsafe_component = Path::new(trimmed).components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    });
    if trimmed.is_empty()
        || trimmed.starts_with('~')
        || Path::new(trimmed).is_absolute()
        || trimmed.contains('$')
        || trimmed.contains(':')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || has_unsafe_component
    {
        return Err(PreferencesError::Onefold(format!(
            "Refused Onefold overlay outside the selected folder: {raw}"
        )));
    }
    Ok(())
}

fn ensure_path_within_root(
    path: &Path,
    canon_root: &Path,
    label: &str,
) -> Result<PathBuf, PreferencesError> {
    let canon = fs::canonicalize(path).map_err(|e| {
        PreferencesError::Onefold(format!(
            "Could not verify Onefold {label} '{}': {e}",
            path.display()
        ))
    })?;
    if !canon.starts_with(canon_root) {
        return Err(PreferencesError::Onefold(format!(
            "Refused Onefold {label} outside the selected folder: {}",
            path.display()
        )));
    }
    Ok(canon)
}

fn reject_escaping_symlinks_under(dir: &Path, canon_root: &Path) -> Result<(), PreferencesError> {
    const MAX_ENTRIES: usize = 4_096;
    let mut stack = vec![dir.to_path_buf()];
    let mut seen = 0usize;
    while let Some(cur) = stack.pop() {
        let entries = fs::read_dir(&cur).map_err(|e| {
            PreferencesError::Onefold(format!(
                "Could not read Onefold folder '{}': {e}",
                cur.display()
            ))
        })?;
        for entry in entries {
            seen = seen.saturating_add(1);
            if seen > MAX_ENTRIES {
                return Err(PreferencesError::Onefold(format!(
                    "Onefold folder exceeds maximum inspectable entry count ({MAX_ENTRIES})."
                )));
            }
            let path = entry
                .map_err(|e| {
                    PreferencesError::Onefold(format!("Could not inspect Onefold entry: {e}"))
                })?
                .path();
            let meta = fs::symlink_metadata(&path).map_err(|e| {
                PreferencesError::Onefold(format!(
                    "Could not stat Onefold entry '{}': {e}",
                    path.display()
                ))
            })?;
            if meta.file_type().is_symlink() {
                ensure_path_within_root(&path, canon_root, "symlink")?;
            } else if meta.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

/// Connects to an existing Onefold folder strictly READ-ONLY with explicit environment roots
/// (automatic host discovery OFF; references excluded by default and surfaced for review).
pub fn inspect_onefold_folder_readonly(
    explicit_home_dir: &Path,
    explicit_config_dir: &Path,
    explicit_data_dir: &Path,
    explicit_t3_dir: &Path,
) -> Result<OnefoldImportPreview, PreferencesError> {
    if fs::symlink_metadata(explicit_config_dir)
        .map_err(|e| PreferencesError::Onefold(format!("Could not read Onefold folder: {e}")))?
        .file_type()
        .is_symlink()
    {
        return Err(PreferencesError::Onefold(
            "Refused symlink Onefold folder; choose the real folder path directly.".into(),
        ));
    }
    let canon_root = fs::canonicalize(explicit_config_dir)
        .map_err(|e| PreferencesError::Onefold(format!("Could not resolve Onefold folder: {e}")))?;
    let manifest_candidate = explicit_config_dir.join("onefold.toml");
    if let Ok(meta) = fs::symlink_metadata(&manifest_candidate) {
        if meta.file_type().is_symlink() {
            return Err(PreferencesError::Onefold(
                "Refused symlink Onefold manifest inside the selected folder.".into(),
            ));
        }
        if meta.is_file() {
            ensure_path_within_root(&manifest_candidate, &canon_root, "manifest")?;
        }
    }
    reject_escaping_symlinks_under(explicit_config_dir, &canon_root)?;
    let env = OnefoldEnv::resolve(
        Some(explicit_home_dir),
        Some(explicit_config_dir),
        Some(explicit_data_dir),
        Some(explicit_t3_dir),
    )
    .map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let loaded =
        LoadedConfig::load(&env, &[]).map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    ensure_path_within_root(&loaded.base_dir, &canon_root, "base folder")?;
    for spec in &loaded.manifest.overlays {
        reject_unsafe_overlay_spec(spec)?;
    }
    for ov in &loaded.overlays {
        let label = format!("overlay '{}'", ov.label);
        ensure_path_within_root(&ov.path, &canon_root, &label)?;
    }
    let bundle =
        render_bundle(&env, &loaded).map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    for frag in &bundle.core_fragments {
        ensure_path_within_root(&frag.source_path, &canon_root, "core file")?;
    }
    for module in &bundle.modules {
        ensure_path_within_root(&module.source_path, &canon_root, "module file")?;
    }

    let core_fragments: Vec<ImportedCoreFragment> = bundle
        .core_fragments
        .iter()
        .enumerate()
        .map(|(index, frag)| {
            let scrubbed = PrivacyShield::scrub_secrets(&frag.content).0;
            ImportedCoreFragment {
                index,
                layer_label: frag.layer_label.clone(),
                source_path: frag.source_path.display().to_string(),
                sha256: sha256_prefixed(scrubbed.as_bytes()),
                text: scrubbed,
            }
        })
        .collect();

    let mut excluded_references_count = 0usize;
    let guide_candidates: Vec<ImportedGuideCandidate> = bundle
        .modules
        .iter()
        .map(|m| {
            let refs: Vec<String> = m.references.iter().map(|r| r.rel_path.clone()).collect();
            excluded_references_count = excluded_references_count.saturating_add(refs.len());
            let restricted = m
                .runtimes
                .as_ref()
                .map(|rts| rts.iter().map(|r| r.as_str().to_owned()).collect())
                .unwrap_or_default();
            let body = PrivacyShield::scrub_secrets(&m.body).0;
            ImportedGuideCandidate {
                id: m.id.clone(),
                layer_label: m.layer_label.clone(),
                source_path: m.source_path.display().to_string(),
                when: m.when.clone(),
                inline_hint: m.inline.clone(),
                restricted_runtimes: restricted,
                sha256: sha256_prefixed(body.as_bytes()),
                body,
                excluded_reference_paths: refs,
            }
        })
        .collect();

    let mut warnings = bundle.warnings;
    if excluded_references_count > 0 {
        warnings.push(format!(
            "Excluded {excluded_references_count} reference file(s) by default; \
             review references separately before any export."
        ));
    }

    Ok(OnefoldImportPreview {
        config_dir: explicit_config_dir.display().to_string(),
        input_sha256: bundle.input_sha256,
        layer_labels: bundle.layer_labels,
        core_fragments,
        guide_candidates,
        excluded_references_count,
        warnings,
    })
}

/// Accepts user-selected items/guides from a read-only Onefold preview into local Cloak copies.
///
/// - Preserves full guide bodies (never truncated at 500 chars).
/// - Changed content SHA-256 requires fresh user review (`Pending` until explicitly approved).
/// - Runtime-restricted modules are explicitly marked as user-created local copies.
pub fn accept_onefold_import(
    doc: &mut PreferencesDocument,
    preview: &OnefoldImportPreview,
    selected_core_indices: &BTreeSet<usize>,
    selected_guide_ids: &BTreeSet<String>,
    auto_approve: bool,
) -> Result<(usize, usize), PreferencesError> {
    let mut imported_items = 0usize;
    let mut imported_guides = 0usize;

    for frag in &preview.core_fragments {
        if !selected_core_indices.contains(&frag.index) {
            continue;
        }
        for raw_line in frag.text.lines() {
            let clean = raw_line.trim().trim_start_matches(['-', '*', '•']).trim();
            if clean.is_empty() || clean.starts_with('#') {
                continue;
            }
            let line_sha256 = sha256_prefixed(clean.as_bytes());
            let norm_clean = normalize_import_ws(clean);
            let already_imported = doc.items.iter().any(|existing| match &existing.source {
                PreferenceSource::OnefoldImport {
                    source_path,
                    source_sha256,
                    ..
                } => {
                    source_path == &frag.source_path
                        && (source_sha256 == &line_sha256
                            || normalize_import_ws(&existing.text) == norm_clean)
                }
                _ => false,
            });
            if already_imported {
                // Skip unchanged line from the same source; preserve local edits & dismissal choices.
                continue;
            }
            let src = PreferenceSource::OnefoldImport {
                source_path: frag.source_path.clone(),
                layer_label: frag.layer_label.clone(),
                source_sha256: line_sha256,
            };
            let item = if auto_approve {
                PreferenceItem::new_approved(
                    AiProfileCategory::HowIWork,
                    clean,
                    PreferenceScope::OnThisDeviceCloakAgent,
                    src,
                )?
            } else {
                PreferenceItem::new_candidate(
                    AiProfileCategory::HowIWork,
                    clean,
                    PreferenceScope::OnThisDeviceCloakAgent,
                    src,
                )?
            };
            doc.add_or_update_item(item);
            imported_items += 1;
        }
    }

    for cand in &preview.guide_candidates {
        if !selected_guide_ids.contains(&cand.id) {
            continue;
        }
        // 1. Check if this exact upstream Onefold source path was already imported.
        let same_source_id = doc.guides.iter().find_map(|g| match &g.source {
            GuideSource::OnefoldLocalCopy {
                original_path,
                original_sha256,
                ..
            } if original_path == &cand.source_path => Some((
                g.id.clone(),
                g.title.clone(),
                original_sha256 == &cand.sha256 || g.body_sha256 == cand.sha256,
            )),
            _ => None,
        });

        let (target_id, target_title, status) =
            if let Some((existing_id, existing_title, unchanged)) = same_source_id {
                if unchanged {
                    // Skip unchanged guide from the same source; preserve edits, dismissal & sharing.
                    continue;
                }
                // Same upstream Onefold file changed -> reset to Pending for fresh review.
                (existing_id, existing_title, PreferenceStatus::Pending)
            } else if doc.guides.iter().any(|g| g.id == cand.id) {
                // Different source collides with an existing guide ID (e.g. local "writing" guide):
                // keep BOTH by allocating a separate candidate ID so the original is never overwritten!
                let short_hash = cand.sha256.strip_prefix("sha256:").unwrap_or(&cand.sha256);
                let suffix: String = short_hash.chars().take(8).collect();
                let mut candidate_id = format!("{}-import-{suffix}", cand.id);
                let mut counter = 2usize;
                while doc.guides.iter().any(|g| g.id == candidate_id) {
                    candidate_id = format!("{}-import-{suffix}-{counter}", cand.id);
                    counter += 1;
                }
                let status = if auto_approve {
                    PreferenceStatus::Approved
                } else {
                    PreferenceStatus::Pending
                };
                (
                    candidate_id,
                    format!("{} (Onefold import)", cand.id),
                    status,
                )
            } else {
                let status = if auto_approve {
                    PreferenceStatus::Approved
                } else {
                    PreferenceStatus::Pending
                };
                (cand.id.clone(), cand.id.clone(), status)
            };

        let mut scopes = BTreeSet::new();
        scopes.insert(PreferenceScope::OnThisDeviceCloakAgent);
        let guide = PreferenceGuide {
            id: target_id,
            title: target_title,
            when: cand.when.clone(),
            inline_hint: cand.inline_hint.clone(),
            body: cand.body.clone(),
            status,
            enabled: status == PreferenceStatus::Approved,
            scopes,
            approved_share_targets: BTreeSet::new(),
            source: GuideSource::OnefoldLocalCopy {
                original_path: cand.source_path.clone(),
                layer_label: cand.layer_label.clone(),
                original_sha256: cand.sha256.clone(),
                repurposed_from_runtimes: cand.restricted_runtimes.clone(),
            },
            body_sha256: cand.sha256.clone(),
            references_excluded: !cand.excluded_reference_paths.is_empty(),
            updated_at: Utc::now(),
        };
        doc.upsert_guide(guide);
        imported_guides += 1;
    }

    Ok((imported_items, imported_guides))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareTargetDiffView {
    pub app: ShareTargetApp,
    pub destination_path: String,
    pub status: String,
    pub projected_bytes: usize,
    pub existing_user_bytes: usize,
    pub backup_will_be_created: bool,
    pub has_conflict: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharePlanPreview {
    pub plan_id: String,
    pub plan_digest_sha256: String,
    pub source_revision_counter: u64,
    pub target_apps: Vec<ShareTargetApp>,
    pub included_item_ids: Vec<String>,
    pub included_guide_ids: Vec<String>,
    pub excluded_private_count: usize,
    pub targets: Vec<ShareTargetDiffView>,
    pub retired_paths: Vec<String>,
    pub warnings: Vec<String>,
    pub disclosure: String,
    pub can_apply: bool,
}

/// Host-held pending share plan binding the exact staged Onefold config, target roots,
/// `InstallPlan`, and canonical JCS digest. Never exposed to workers.
pub struct PendingSharePlan {
    pub preview: SharePlanPreview,
    pub staged_config_dir: PathBuf,
    pub target_home_dir: PathBuf,
    pub cloak_onefold_data_dir: PathBuf,
    pub unused_t3_dir: PathBuf,
    install_plan: InstallPlan,
    loaded: LoadedConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareApplyResult {
    pub plan_id: String,
    pub applied_targets: Vec<String>,
    pub backup_paths: Vec<String>,
    pub doctor_ok: bool,
    pub doctor_findings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareCheckReport {
    pub ok: bool,
    pub target_statuses: Vec<(String, String, Vec<String>)>,
    pub asset_statuses: Vec<(String, String, Vec<String>)>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovePlanPreview {
    pub target_home_dir: String,
    pub items_to_remove: Vec<(String, String, usize)>,
    pub backups_remaining: Vec<String>,
    pub disclosure: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveResult {
    pub removed_count: usize,
    pub preserved_user_lines_total: usize,
    pub backups_remaining: Vec<String>,
}

/// Builds a fresh filtered Onefold export bundle containing ONLY items & guides explicitly
/// approved for EVERY selected destination app (§5 privacy rule), then plans install & diff.
///
/// Writes nothing to any destination app home during planning.
pub fn plan_share_to_apps(
    doc: &PreferencesDocument,
    target_apps: &[ShareTargetApp],
    target_home_dir: &Path,
    cloak_onefold_data_dir: &Path,
) -> Result<PendingSharePlan, PreferencesError> {
    if target_apps.is_empty() {
        return Err(PreferencesError::NoDestinationsSelected);
    }
    let unique_targets: BTreeSet<ShareTargetApp> = target_apps.iter().copied().collect();
    let ordered_targets: Vec<ShareTargetApp> = unique_targets.iter().copied().collect();

    // §5: Strictly include ONLY items/guides approved for EVERY selected destination!
    let mut approved_items = Vec::new();
    let mut excluded_private_count = 0usize;
    for item in &doc.items {
        let eligible = item.status == PreferenceStatus::Approved
            && item.enabled
            && item.scopes.contains(&PreferenceScope::ShareableExternal)
            && ordered_targets
                .iter()
                .all(|t| item.approved_share_targets.contains(t))
            && PrivacyShield::detect_secrets(&item.text).is_empty();
        if eligible {
            approved_items.push(item);
        } else {
            excluded_private_count += 1;
        }
    }

    let mut approved_guides = Vec::new();
    for guide in &doc.guides {
        let eligible = guide.status == PreferenceStatus::Approved
            && guide.enabled
            && guide.scopes.contains(&PreferenceScope::ShareableExternal)
            && ordered_targets
                .iter()
                .all(|t| guide.approved_share_targets.contains(t))
            && PrivacyShield::detect_secrets(&guide.body).is_empty();
        if eligible {
            approved_guides.push(guide);
        } else {
            excluded_private_count += 1;
        }
    }

    // Stage into a plan-specific directory under `<data_dir>/pending_plans/<plan_id>` so a
    // cancelled preview NEVER clobbers the active applied bundle or any destination app home.
    let plan_id = format!("share-plan-{}", Uuid::new_v4().simple());
    let staged_config_dir = cloak_onefold_data_dir.join("pending_plans").join(&plan_id);
    let unused_t3_dir = cloak_onefold_data_dir.join("t3_disabled");
    if staged_config_dir.exists() {
        fs::remove_dir_all(&staged_config_dir)?;
    }
    fs::create_dir_all(staged_config_dir.join("modules"))?;
    fs::create_dir_all(cloak_onefold_data_dir)?;

    let rt_list: Vec<String> = ordered_targets
        .iter()
        .map(|t| format!("\"{}\"", t.to_onefold_runtime().as_str()))
        .collect();
    let manifest_toml = format!(
        "schema = 1\nruntimes = [{}]\n\n[t3]\ndiscover = false\nlink_antigravity = false\n",
        rt_list.join(", ")
    );
    fs::write(staged_config_dir.join("onefold.toml"), manifest_toml)?;

    let core_md = if approved_items.is_empty() {
        "# Shared Cloak Preferences\n\n(No short preferences selected for sharing.)\n".to_owned()
    } else {
        let bullets: Vec<String> = approved_items
            .iter()
            .map(|i| format!("- {}", i.text))
            .collect();
        format!("# Shared Cloak Preferences\n\n{}\n", bullets.join("\n"))
    };
    fs::write(staged_config_dir.join("core.md"), core_md)?;

    for guide in &approved_guides {
        let mut front = format!("---\nwhen: {:?}\n", guide.when);
        if let Some(ref inl) = guide.inline_hint {
            front.push_str(&format!("inline: {:?}\n", inl));
        }
        front.push_str("---\n\n");
        front.push_str(guide.body.trim());
        front.push('\n');
        fs::write(
            staged_config_dir
                .join("modules")
                .join(format!("{}.md", guide.id)),
            front,
        )?;
    }

    let env = OnefoldEnv::resolve(
        Some(target_home_dir),
        Some(&staged_config_dir),
        Some(cloak_onefold_data_dir),
        Some(&unused_t3_dir),
    )
    .map_err(|e| PreferencesError::Onefold(e.to_string()))?;

    let mut loaded =
        LoadedConfig::load(&env, &[]).map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    // Pin exact selected target runtimes in memory so cancelled previews never write host.toml.
    loaded.host_runtimes_override = Some(
        ordered_targets
            .iter()
            .map(|t| t.to_onefold_runtime())
            .collect(),
    );
    let bundle =
        render_bundle(&env, &loaded).map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let target_plan = resolve_targets(&env, &loaded);
    let budget_rows = bundle.budget_rows(&env, None);
    let diff = diff_install(&env, &loaded, &bundle, &target_plan)
        .map_err(|e| PreferencesError::Onefold(e.to_string()))?;

    // Check for pre-existing unmanaged conflicts (never force a conflict!).
    let mut warnings = diff.warnings.clone();
    if diff.has_conflicts {
        for row in &diff.targets {
            if row.status == "conflict" {
                warnings.push(format!(
                    "Conflict at {}: {}",
                    row.path.display(),
                    row.note
                        .as_deref()
                        .unwrap_or("unmanaged or externally modified markers")
                ));
            }
        }
        return Err(PreferencesError::ExternalOwnerConflict(warnings.join("; ")));
    }

    let install_plan = plan_install(&env, &loaded, &bundle, &target_plan, false, false)
        .map_err(|e| PreferencesError::Onefold(e.to_string()))?;

    let targets_view: Vec<ShareTargetDiffView> = diff
        .targets
        .iter()
        .map(|row| {
            let budget = budget_rows.iter().find(|b| b.runtime == row.runtime);
            let planned = install_plan
                .targets
                .iter()
                .find(|t| t.runtime == row.runtime);
            let has_conflict = row.status == "conflict";
            let backup_will_be_created =
                planned.is_some_and(|p| p.needs_first_touch_backup || p.needs_override_backup);
            let app = ordered_targets
                .iter()
                .copied()
                .find(|app| app.to_onefold_runtime() == row.runtime)
                .ok_or_else(|| PreferencesError::Onefold("Unexpected copy destination.".into()))?;
            Ok(ShareTargetDiffView {
                app,
                destination_path: row.path.display().to_string(),
                status: row.status.clone(),
                projected_bytes: budget
                    .map(|b| b.total_projected_bytes)
                    .or_else(|| planned.map(|p| p.total_bytes))
                    .unwrap_or(0),
                existing_user_bytes: budget.map(|b| b.existing_user_bytes).unwrap_or(0),
                backup_will_be_created,
                has_conflict,
                detail: row
                    .note
                    .clone()
                    .unwrap_or_else(|| format!("Action: {}", row.status)),
            })
        })
        .collect::<Result<_, PreferencesError>>()?;

    let retired_paths: Vec<String> = install_plan
        .target_retirements
        .iter()
        .map(|r| r.path.display().to_string())
        .collect();

    let included_item_ids: Vec<String> = approved_items.iter().map(|i| i.id.to_string()).collect();
    let included_guide_ids: Vec<String> = approved_guides.iter().map(|g| g.id.clone()).collect();

    // Exact-effect JCS digest binding source revision, target set, expected hashes, and effects.
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct PlanDigestInput<'a> {
        schema: u32,
        source_revision_counter: u64,
        bundle_input_sha256: &'a str,
        block_sha256: &'a str,
        target_apps: &'a [ShareTargetApp],
        included_item_ids: &'a [String],
        included_guide_ids: &'a [String],
        targets: &'a [ShareTargetDiffView],
        retired_paths: &'a [String],
    }
    let plan_digest_sha256 = sha256_prefixed_jcs(&PlanDigestInput {
        schema: 1,
        source_revision_counter: doc.revision_counter,
        bundle_input_sha256: &install_plan.input_sha256,
        block_sha256: &install_plan.block_sha256,
        target_apps: &ordered_targets,
        included_item_ids: &included_item_ids,
        included_guide_ids: &included_guide_ids,
        targets: &targets_view,
        retired_paths: &retired_paths,
    })
    .map_err(|e| PreferencesError::Jcs(e.to_string()))?;

    let preview = SharePlanPreview {
        plan_id,
        plan_digest_sha256,
        source_revision_counter: doc.revision_counter,
        target_apps: ordered_targets,
        included_item_ids,
        included_guide_ids,
        excluded_private_count,
        targets: targets_view,
        retired_paths,
        warnings,
        disclosure: SHARE_DISCLOSURE_NOTE.to_owned(),
        can_apply: true,
    };

    Ok(PendingSharePlan {
        preview,
        staged_config_dir,
        target_home_dir: target_home_dir.to_path_buf(),
        cloak_onefold_data_dir: cloak_onefold_data_dir.to_path_buf(),
        unused_t3_dir,
        install_plan,
        loaded,
    })
}

/// Applies an owner-approved pending share plan after exact digest + on-disk TOCTOU revalidation,
/// then runs Onefold Doctor to verify installed copies and surface any findings.
pub fn apply_share_plan(
    pending: PendingSharePlan,
    expected_plan_digest: &str,
    owner_approved: bool,
) -> Result<ShareApplyResult, PreferencesError> {
    if !owner_approved {
        return Err(PreferencesError::OwnerApprovalRequired);
    }
    if pending.preview.plan_digest_sha256 != expected_plan_digest {
        return Err(PreferencesError::SharePlanDigestMismatch);
    }
    let env = OnefoldEnv::resolve(
        Some(&pending.target_home_dir),
        Some(&pending.staged_config_dir),
        Some(&pending.cloak_onefold_data_dir),
        Some(&pending.unused_t3_dir),
    )
    .map_err(|e| PreferencesError::Onefold(e.to_string()))?;

    let applied = apply_install(&env, &pending.loaded, pending.install_plan)
        .map_err(|e| PreferencesError::Onefold(e.to_string()))?;

    // Promote this approved staged bundle to `active_bundle` and record active runtimes
    // ONLY after `apply_install` succeeds (leaving cancelled plans non-destructive).
    let active_dir = pending.cloak_onefold_data_dir.join("active_bundle");
    promote_dir_contents(&pending.staged_config_dir, &active_dir)?;
    let active_runtimes_json = serde_json::to_string(&pending.preview.target_apps)
        .map_err(|e| PreferencesError::Jcs(e.to_string()))?;
    fs::write(
        pending
            .cloak_onefold_data_dir
            .join("cloak_active_runtimes.json"),
        active_runtimes_json,
    )?;
    let _ = fs::remove_dir_all(&pending.staged_config_dir);

    let active_env = OnefoldEnv::resolve(
        Some(&pending.target_home_dir),
        Some(&active_dir),
        Some(&pending.cloak_onefold_data_dir),
        Some(&pending.unused_t3_dir),
    )
    .map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let mut active_loaded = LoadedConfig::load(&active_env, &[])
        .map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    active_loaded.host_runtimes_override = Some(
        pending
            .preview
            .target_apps
            .iter()
            .map(|t| t.to_onefold_runtime())
            .collect(),
    );
    let bundle = render_bundle(&active_env, &active_loaded)
        .map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let target_plan = resolve_targets(&active_env, &active_loaded);
    let doctor: DoctorReport =
        run_doctor(&active_env, &active_loaded, &bundle, &target_plan, false)
            .map_err(|e| PreferencesError::Onefold(e.to_string()))?;

    let mut findings = doctor.warnings.clone();
    for row in &doctor.targets {
        for f in &row.findings {
            findings.push(format!("{}: {f}", row.path.display()));
        }
    }
    for row in &doctor.assets {
        for f in &row.findings {
            findings.push(format!("{}: {f}", row.path.display()));
        }
    }

    Ok(ShareApplyResult {
        plan_id: pending.preview.plan_id,
        applied_targets: applied
            .targets
            .iter()
            .map(|t| t.path.display().to_string())
            .collect(),
        backup_paths: applied
            .override_backups
            .iter()
            .map(|b| b.backup_path.display().to_string())
            .collect(),
        doctor_ok: doctor.ok,
        doctor_findings: findings,
    })
}

/// Runs Onefold Doctor to check installed external copies for drift, tampering, or orphans.
pub fn check_shared_targets(
    target_home_dir: &Path,
    cloak_onefold_data_dir: &Path,
) -> Result<ShareCheckReport, PreferencesError> {
    let active_dir = cloak_onefold_data_dir.join("active_bundle");
    let unused_t3_dir = cloak_onefold_data_dir.join("t3_disabled");
    let env = OnefoldEnv::resolve(
        Some(target_home_dir),
        Some(&active_dir),
        Some(cloak_onefold_data_dir),
        Some(&unused_t3_dir),
    )
    .map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let mut loaded =
        LoadedConfig::load(&env, &[]).map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    if let Ok(raw) = fs::read_to_string(cloak_onefold_data_dir.join("cloak_active_runtimes.json"))
        && let Ok(apps) = serde_json::from_str::<Vec<ShareTargetApp>>(&raw)
    {
        loaded.host_runtimes_override = Some(apps.iter().map(|t| t.to_onefold_runtime()).collect());
    }
    let bundle =
        render_bundle(&env, &loaded).map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let target_plan = resolve_targets(&env, &loaded);
    let report = run_doctor(&env, &loaded, &bundle, &target_plan, false)
        .map_err(|e| PreferencesError::Onefold(e.to_string()))?;

    Ok(ShareCheckReport {
        ok: report.ok,
        target_statuses: report
            .targets
            .into_iter()
            .map(|t| {
                (
                    t.path.display().to_string(),
                    t.health.as_str().to_owned(),
                    t.findings,
                )
            })
            .collect(),
        asset_statuses: report
            .assets
            .into_iter()
            .map(|a| {
                (
                    a.path.display().to_string(),
                    a.health.as_str().to_owned(),
                    a.findings,
                )
            })
            .collect(),
        warnings: report.warnings,
    })
}

/// Previews removal of Cloak-managed Onefold blocks while preserving user text outside markers
/// and disclosing any backup files left behind.
pub fn plan_remove_targets(
    target_home_dir: &Path,
    cloak_onefold_data_dir: &Path,
) -> Result<RemovePlanPreview, PreferencesError> {
    let active_dir = cloak_onefold_data_dir.join("active_bundle");
    let unused_t3_dir = cloak_onefold_data_dir.join("t3_disabled");
    let env = OnefoldEnv::resolve(
        Some(target_home_dir),
        Some(&active_dir),
        Some(cloak_onefold_data_dir),
        Some(&unused_t3_dir),
    )
    .map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let outcome =
        uninstall(&env, false, false).map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let backups = list_backup_files(&env.backups_dir());
    Ok(RemovePlanPreview {
        target_home_dir: target_home_dir.display().to_string(),
        items_to_remove: outcome
            .items
            .into_iter()
            .map(|i| {
                (
                    i.path.display().to_string(),
                    i.description,
                    i.preserved_user_lines,
                )
            })
            .collect(),
        backups_remaining: backups,
        disclosure: concat!(
            "User lines outside Cloak-managed markers are preserved. ",
            "Any local backup files are listed above."
        )
        .into(),
    })
}

/// Applies removal after explicit owner approval.
pub fn apply_remove_plan(
    target_home_dir: &Path,
    cloak_onefold_data_dir: &Path,
    owner_approved: bool,
) -> Result<RemoveResult, PreferencesError> {
    if !owner_approved {
        return Err(PreferencesError::OwnerApprovalRequired);
    }
    let active_dir = cloak_onefold_data_dir.join("active_bundle");
    let unused_t3_dir = cloak_onefold_data_dir.join("t3_disabled");
    let env = OnefoldEnv::resolve(
        Some(target_home_dir),
        Some(&active_dir),
        Some(cloak_onefold_data_dir),
        Some(&unused_t3_dir),
    )
    .map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let outcome =
        uninstall(&env, true, false).map_err(|e| PreferencesError::Onefold(e.to_string()))?;
    let removed_count = outcome.items.len();
    let preserved_user_lines_total = outcome.items.iter().map(|i| i.preserved_user_lines).sum();
    let backups = list_backup_files(&env.backups_dir());
    Ok(RemoveResult {
        removed_count,
        preserved_user_lines_total,
        backups_remaining: backups,
    })
}

fn promote_dir_contents(src: &Path, dst: &Path) -> Result<(), PreferencesError> {
    if dst.exists() {
        fs::remove_dir_all(dst)?;
    }
    copy_dir_recursive(src, dst)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), PreferencesError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

fn list_backup_files(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() {
            out.push(p.display().to_string());
        }
    }
    out.sort();
    out
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

fn normalize_import_ws(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}
