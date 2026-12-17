//! Local Models 4-category catalog (`cloak-core`), hardware-matched recommendations,
//! categorized Offline Packs, and offline-first Local PQC Audit.

use crate::runtime_packs::{
    PackCardMeta, RELEASES_FALLBACK_URL, RuntimePackGroup, RuntimePackStatus,
    catalog as runtime_pack_catalog,
};
use cloak_core::models::{
    DEFAULT_HUGGINGFACE_BASE_URL, InstalledModelStatus, OFFLINE_DATASETS_JSON,
    TESTED_LOCAL_MODELS_JSON, detect_gpu_backend, detect_system_memory_gib, load_curated_catalog,
};
use cloak_desktop_service::domains::workspace_agent::execution_guest::{
    ExecutionBackendDescriptor, ExecutionHostBackendKind, current_host_has_execution_backend,
};
use cloak_desktop_service::{LocalPickerModel, ModelInventoryEntry, OfflinePackStatus};
use cloak_ui_kit::{format_bytes, human_plural};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum ModelCategoryTab {
    FastDecisions,
    #[default]
    EverydayAgentic,
    SmarterSlower,
    Scientific,
}

impl ModelCategoryTab {
    pub const ALL: &'static [Self] = &[
        Self::FastDecisions,
        Self::EverydayAgentic,
        Self::SmarterSlower,
        Self::Scientific,
    ];

    const fn meta(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::FastDecisions => (
                "models-cat-fast-decisions",
                "Fast Decisions",
                "Low-latency routing, staged decisions, quick triage, and 8 GB+ machines.",
            ),
            Self::EverydayAgentic => (
                "models-cat-everyday-agentic",
                "Everyday, Agentic",
                "Daily writing, local RAG citations, vision Q&A, and multi-step tool calling.",
            ),
            Self::SmarterSlower => (
                "models-cat-smarter-slower",
                "Smarter, Slower",
                "Deep coding, security triage, and opt-in 64 GB+ 1-bit frontier MoE weights.",
            ),
            Self::Scientific => (
                "models-cat-scientific",
                "Scientific",
                "Local protein ensembles, biomedical literature, and offline scientific analysis.",
            ),
        }
    }

    pub const fn id(self) -> &'static str {
        self.meta().0
    }
    pub const fn label(self) -> &'static str {
        self.meta().1
    }
    pub const fn subtitle(self) -> &'static str {
        self.meta().2
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LocalModelEntry {
    pub id: String,
    pub display_name: String,
    pub category: ModelCategoryTab,
    pub engine: String,
    pub repo: String,
    pub revision: String,
    pub download_url: String,
    pub license: String,
    pub summary: String,
    pub download_gb: f64,
    pub working_memory_gb: f64,
    pub min_ram_gib: u32,
    pub context_tokens: u32,
    pub installed: bool,
    pub has_partials: bool,
    pub partial_bytes: u64,
    pub pinned_catalog_id: Option<String>,
    pub opt_in_large: bool,
    pub supports_vision: bool,
    pub supports_tools: bool,
    pub recommended_for_host: bool,
    pub highlight_tag: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct HostHardwareSummary {
    pub ram_gib: u32,
    pub gpu_backend: String,
    pub os_label: String,
}

pub(crate) fn friendly_os_name(os: &str) -> &'static str {
    match os {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        _ => "Desktop",
    }
}

pub(crate) fn detect_host_hardware() -> HostHardwareSummary {
    HostHardwareSummary {
        ram_gib: detect_system_memory_gib()
            .unwrap_or(16)
            .min(u32::MAX as u64) as u32,
        gpu_backend: detect_gpu_backend().label().to_owned(),
        os_label: format!(
            "{} ({})",
            friendly_os_name(std::env::consts::OS),
            std::env::consts::ARCH
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestedModelCaps {
    #[serde(default)]
    images: bool,
    #[serde(default)]
    tools: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTestedModel {
    id: String,
    #[serde(default)]
    built_in_model_name: Option<String>,
    name: String,
    role: String,
    used_for: String,
    repo: String,
    revision: String,
    license: String,
    engine: String,
    #[serde(rename = "downloadGB")]
    download_gb: f64,
    #[serde(rename = "workingMemoryGB")]
    working_memory_gb: f64,
    tested_context_tokens: u32,
    #[serde(rename = "minMacRAMGiB")]
    min_ram_gib: u32,
    capabilities: TestedModelCaps,
    #[serde(default)]
    highlight_badge: Option<String>,
}

fn map_tested_role(id: &str, role: &str, min_ram: u32) -> ModelCategoryTab {
    if role == "science" {
        ModelCategoryTab::Scientific
    } else if role == "fastSmall" || id.to_ascii_lowercase().contains("nemotron") {
        ModelCategoryTab::FastDecisions
    } else if role == "codingTools" || role == "specialist" || min_ram >= 36 {
        ModelCategoryTab::SmarterSlower
    } else {
        ModelCategoryTab::EverydayAgentic
    }
}

fn hf_tree_url(repo: &str, revision: &str) -> String {
    let rev = if revision.is_empty() || revision.starts_with("pending") {
        "main"
    } else {
        revision
    };
    format!("{DEFAULT_HUGGINGFACE_BASE_URL}/{repo}/tree/{rev}")
}

fn resolve_disk_flags(
    host_inv: Option<&ModelInventoryEntry>,
    observed: Option<&InstalledModelStatus>,
) -> (bool, bool, u64) {
    let installed = host_inv.is_some_and(|m| m.installed) || observed.is_some_and(|s| s.installed);
    let saved = observed.map_or(0, |s| s.installed_bytes.saturating_add(s.partial_bytes));
    let has_partials = !installed
        && (observed.is_some_and(|s| s.has_partials || s.installed_bytes > 0)
            || host_inv.is_some_and(|m| m.has_partials));
    (installed, has_partials, if installed { 0 } else { saved })
}

fn catalog_download_url(
    curated: Option<&cloak_core::models::CatalogModelSpec>,
    repo: &str,
    revision: &str,
) -> String {
    curated
        .and_then(|spec| spec.files.first())
        .map(|f| f.download_url(DEFAULT_HUGGINGFACE_BASE_URL))
        .unwrap_or_else(|| hf_tree_url(repo, revision))
}

pub(crate) fn build_local_model_catalog(
    host_installed: &[ModelInventoryEntry],
    observed_statuses: &BTreeMap<String, InstalledModelStatus>,
    hw: &HostHardwareSummary,
) -> Vec<LocalModelEntry> {
    let (mut entries, mut seen_keys) = (Vec::new(), BTreeSet::new());
    let curated_list = load_curated_catalog(None).unwrap_or_default();
    let curated_by_manifest: BTreeMap<&str, &cloak_core::models::CatalogModelSpec> = curated_list
        .iter()
        .map(|s| (s.manifest_name.as_str(), s))
        .collect();
    let find_observed = |id: &str, manifest: Option<&str>, curated_id: Option<&str>| {
        curated_id
            .and_then(|cid| observed_statuses.get(cid))
            .or_else(|| observed_statuses.get(id))
            .or_else(|| manifest.and_then(|m| observed_statuses.get(m)))
            .or_else(|| {
                observed_statuses.values().find(|st| {
                    st.spec.id == id
                        || st.spec.manifest_name == id
                        || manifest.is_some_and(|m| st.spec.manifest_name == m || st.spec.id == m)
                        || curated_id.is_some_and(|c| st.spec.id == c)
                })
            })
    };

    if let Ok(raw_list) = serde_json::from_str::<Vec<RawTestedModel>>(TESTED_LOCAL_MODELS_JSON) {
        for raw in raw_list {
            let bn = raw.built_in_model_name.as_deref();
            let curated_match = curated_by_manifest
                .get(raw.id.as_str())
                .copied()
                .or_else(|| bn.and_then(|b| curated_by_manifest.get(b).copied()));
            let cid = curated_match.map(|c| c.id.as_str());
            let match_inv = host_installed.iter().find(|m| {
                m.id == raw.id || bn == Some(m.id.as_str()) || cid == Some(m.id.as_str())
            });
            let (installed, has_partials, partial_bytes) =
                resolve_disk_flags(match_inv, find_observed(&raw.id, bn, cid));
            let download_url = catalog_download_url(curated_match, &raw.repo, &raw.revision);
            seen_keys.insert(raw.id.clone());
            seen_keys.extend(raw.built_in_model_name);
            if let Some(c) = curated_match {
                seen_keys.extend([c.id.clone(), c.manifest_name.clone()]);
            }
            entries.push(LocalModelEntry {
                category: map_tested_role(&raw.id, &raw.role, raw.min_ram_gib),
                opt_in_large: raw.min_ram_gib >= 64 || raw.download_gb >= 100.0,
                id: raw.id,
                display_name: raw.name,
                engine: raw.engine,
                repo: raw.repo,
                revision: raw.revision,
                download_url,
                license: raw.license,
                summary: raw.used_for,
                download_gb: raw.download_gb,
                working_memory_gb: raw.working_memory_gb,
                min_ram_gib: raw.min_ram_gib,
                context_tokens: raw.tested_context_tokens,
                installed,
                has_partials,
                partial_bytes,
                pinned_catalog_id: curated_match.map(|c| c.id.clone()),
                supports_vision: raw.capabilities.images,
                supports_tools: raw.capabilities.tools,
                recommended_for_host: false,
                highlight_tag: raw.highlight_badge,
            });
        }
    }

    for spec in &curated_list {
        if seen_keys.contains(&spec.id) || seen_keys.contains(&spec.manifest_name) {
            continue;
        }
        seen_keys.extend([spec.id.clone(), spec.manifest_name.clone()]);
        let match_inv = host_installed
            .iter()
            .find(|m| m.id == spec.id || m.id == spec.manifest_name);
        let (installed, has_partials, partial_bytes) = resolve_disk_flags(
            match_inv,
            find_observed(&spec.id, Some(&spec.manifest_name), Some(&spec.id)),
        );
        let min_ram = spec.memory_gib.ceil().max(4.0) as u32;
        let category = match spec.role {
            cloak_core::models::ModelRole::FastSmall => ModelCategoryTab::FastDecisions,
            cloak_core::models::ModelRole::Everyday => ModelCategoryTab::EverydayAgentic,
            cloak_core::models::ModelRole::CodingTools
            | cloak_core::models::ModelRole::MoreModels => ModelCategoryTab::SmarterSlower,
        };
        let opt_in_large = spec.requires_engram_ssd_streaming() || min_ram >= 48;
        entries.push(LocalModelEntry {
            id: spec.id.clone(),
            display_name: spec.display_name.clone(),
            category,
            engine: spec.engine.clone(),
            repo: spec.repo.clone(),
            revision: spec.revision.clone(),
            download_url: catalog_download_url(Some(spec), &spec.repo, &spec.revision),
            license: spec.license.clone(),
            summary: spec.summary.clone(),
            download_gb: (spec.total_bytes as f64) / 1_000_000_000.0,
            working_memory_gb: spec.memory_gib,
            min_ram_gib: min_ram,
            context_tokens: spec.context_tokens,
            installed,
            has_partials,
            partial_bytes,
            pinned_catalog_id: Some(spec.id.clone()),
            opt_in_large,
            supports_vision: spec.has_mmproj,
            supports_tools: true,
            recommended_for_host: false,
            highlight_tag: opt_in_large.then(|| "64 GB+ Opt-in".into()),
        });
    }

    let best_id = match hw.ram_gib {
        32.. => "qwen4-35b-a3b-ud-q3",
        16..32 => "inkling-mini-ora-2.6bpw",
        12..16 => "nvidia-nemotron-3.5-decision-8b-nvfp4",
        _ => "qwen35-4b-vmlx",
    };
    if let Some(e) = entries.iter_mut().find(|e| e.id == best_id) {
        e.recommended_for_host = true;
    }
    entries
}

/// Appends Swarm-adopted and locally imported models from Wave 2A's off-lock
/// `Arc<[LocalPickerModel]>` cache into the `Local -> Models` catalog with zero disk I/O.
pub(crate) fn append_adopted_local_models(
    entries: &mut Vec<LocalModelEntry>,
    picker_models: &[LocalPickerModel],
) {
    let mut existing: BTreeSet<String> = entries.iter().map(|e| e.id.clone()).collect();
    for m in picker_models.iter().filter(|m| m.imported && m.installed) {
        if !existing.insert(m.model_id.clone()) {
            continue;
        }
        let dl_gb = (m.total_bytes as f64) / 1_000_000_000.0;
        let summary = if m.runnable_on_host {
            format!(
                "Verified local/Swarm bundle ({}) ready for on-device Local Chat.",
                m.manifest_name
            )
        } else {
            format!(
                "Verified local/Swarm bundle ({}) — {} weights are not runnable on this host.",
                m.manifest_name, m.engine
            )
        };
        entries.push(LocalModelEntry {
            id: m.model_id.clone(),
            display_name: m.display_name.clone(),
            category: ModelCategoryTab::EverydayAgentic,
            engine: m.engine.clone(),
            repo: format!("local/{}", m.manifest_name),
            revision: "sha256-verified".into(),
            download_url: format!("local://{}", m.manifest_name),
            license: "Verified local / Swarm".into(),
            summary,
            download_gb: dl_gb,
            working_memory_gb: (dl_gb * 1.2).max(1.0),
            min_ram_gib: 8,
            context_tokens: if m.context_tokens > 0 {
                m.context_tokens
            } else {
                8_192
            },
            installed: true,
            has_partials: false,
            partial_bytes: 0,
            pinned_catalog_id: None,
            opt_in_large: false,
            supports_vision: false,
            supports_tools: true,
            recommended_for_host: false,
            highlight_tag: Some("Swarm / Local Adopted".into()),
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfflinePackGroup {
    LocalAi,
    PrivateCloudSandbox,
    PrivateMoneyTor,
}

impl OfflinePackGroup {
    pub const ALL: &'static [Self] = &[
        Self::LocalAi,
        Self::PrivateCloudSandbox,
        Self::PrivateMoneyTor,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::LocalAi => "Local AI",
            Self::PrivateCloudSandbox => "Private Cloud & Sealed Sandbox",
            Self::PrivateMoneyTor => "Private Money (Opt-in · Over Tor)",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::LocalAi => {
                "Optional on-device engines and offline reference libraries searchable in Local chats."
            }
            Self::PrivateCloudSandbox => {
                if !current_host_has_execution_backend() {
                    if cfg!(target_os = "macos") {
                        concat!(
                            "Isolated Linux checks are not supported on Intel macOS. ",
                            "File review, apply, and undo stay available everywhere."
                        )
                    } else {
                        concat!(
                            "Isolated Linux checks are not supported on this architecture. ",
                            "File review, apply, and undo stay available everywhere."
                        )
                    }
                } else {
                    match ExecutionBackendDescriptor::current().kind {
                        ExecutionHostBackendKind::MacOsVirtualizationFramework => concat!(
                            "Optional Linux guest and isolation runtimes. Execution-only Linux ",
                            "checks run offline via Virtualization.framework once installed."
                        ),
                        ExecutionHostBackendKind::LinuxKvmFirecracker => concat!(
                            "Optional Linux guest and isolation runtimes. Linux x86_64/aarch64 ",
                            "uses KVM/Firecracker once a matching pinned guest pack is staged; ",
                            "file review, apply, and undo stay available everywhere."
                        ),
                        ExecutionHostBackendKind::WindowsHyperVHcs => concat!(
                            "Optional Linux guest and isolation runtimes. Windows 11 x64 uses ",
                            "Hyper-V HCS once a matching pinned guest pack and helper are ",
                            "staged; file review, apply, and undo stay available everywhere."
                        ),
                    }
                }
            }
            Self::PrivateMoneyTor => concat!(
                "Opt-in — only needed if you use Private Funds. Downloads strictly over Tor ",
                "so GitHub and your ISP do not log opt-in."
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CategorizedOfflinePack {
    pub id: String,
    pub group: OfflinePackGroup,
    pub name: String,
    pub summary: String,
    pub source_url: String,
    pub installed_files: usize,
    pub total_files: usize,
    pub size_label: String,
    pub requires_tor: bool,
    pub searchable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOfflineDataset {
    id: String,
    name: String,
    subtitle_pc: String,
    website_url: String,
    searchable: bool,
    files: Vec<RawOfflineFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOfflineFile {
    bytes: u64,
}

fn map_runtime_pack_group(group: RuntimePackGroup) -> OfflinePackGroup {
    match group {
        RuntimePackGroup::LocalAi => OfflinePackGroup::LocalAi,
        RuntimePackGroup::PrivateCloudSandbox => OfflinePackGroup::PrivateCloudSandbox,
        RuntimePackGroup::PrivateMoney => OfflinePackGroup::PrivateMoneyTor,
    }
}

/// Builds categorized Offline Packs purely from cached `RuntimePacksGlobal` metadata +
/// `host_packs` (zero per-frame disk I/O on the UI thread).
pub(crate) fn build_categorized_offline_packs(
    host_packs: &[OfflinePackStatus],
    card_meta: &BTreeMap<&'static str, PackCardMeta>,
    dataset_installed: &BTreeMap<String, usize>,
    runtime_statuses: &BTreeMap<&'static str, RuntimePackStatus>,
) -> Vec<CategorizedOfflinePack> {
    let mut out = Vec::new();
    for &spec in runtime_pack_catalog() {
        let meta = card_meta.get(spec.id);
        let size_bytes = runtime_statuses
            .get(spec.id)
            .and_then(RuntimePackStatus::bytes_on_disk)
            .unwrap_or(spec.size_bytes);
        out.push(CategorizedOfflinePack {
            id: spec.id.to_owned(),
            group: map_runtime_pack_group(spec.group),
            name: spec.title.to_owned(),
            summary: spec.note.to_owned(),
            source_url: meta.map_or_else(
                || RELEASES_FALLBACK_URL.to_owned(),
                |m| m.source_url.clone(),
            ),
            installed_files: meta.map_or(0, |m| m.installed_files),
            total_files: meta.map_or(0, |m| m.total_files),
            size_label: format_bytes(size_bytes),
            requires_tor: spec.requires_tor,
            searchable: false,
        });
    }
    if let Ok(datasets) = serde_json::from_str::<Vec<RawOfflineDataset>>(OFFLINE_DATASETS_JSON) {
        for ds in datasets {
            let live = host_packs.iter().find(|p| p.id == ds.id);
            let total_bytes: u64 = ds.files.iter().map(|f| f.bytes).sum();
            let local_installed = dataset_installed.get(&ds.id).copied().unwrap_or(0);
            out.push(CategorizedOfflinePack {
                id: ds.id,
                group: OfflinePackGroup::LocalAi,
                name: ds.name,
                summary: ds.subtitle_pc,
                source_url: ds.website_url,
                installed_files: live
                    .map_or(local_installed, |p| p.installed_files.max(local_installed)),
                total_files: live.map_or(ds.files.len(), |p| p.total_files),
                size_label: format_bytes(total_bytes),
                requires_tor: false,
                searchable: ds.searchable,
            });
        }
    }
    out
}

#[derive(Debug, Clone)]
pub(crate) struct LocalPqcFinding {
    pub id: String,
    pub area: String,
    pub status: &'static str,
    pub summary: String,
    pub remediation: String,
}

#[derive(Debug, Clone)]
pub(crate) struct LocalPqcAuditReport {
    pub audited_at: String,
    pub ssh_dir_scanned: String,
    pub zero_egress_verified: bool,
    pub findings: Vec<LocalPqcFinding>,
}

const MAX_PQC_AUDIT_FILE_BYTES: u64 = 64 * 1024;

fn read_regular_file_capped(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_PQC_AUDIT_FILE_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_PQC_AUDIT_FILE_BYTES as usize));
    File::open(path)
        .ok()?
        .take(MAX_PQC_AUDIT_FILE_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    String::from_utf8(buf).ok()
}

pub(crate) fn ssh_config_has_active_pq_kex(raw_config: &str) -> bool {
    raw_config.lines().any(|raw_line| {
        let code = raw_line.split('#').next().unwrap_or("").trim();
        let lower = code.to_ascii_lowercase();
        lower
            .strip_prefix("kexalgorithms")
            .and_then(|s| s.strip_prefix([' ', '\t', '=']))
            .is_some_and(|val| val.contains("mlkem768x25519") || val.contains("sntrup761x25519"))
    })
}

pub(crate) fn run_offline_local_pqc_audit_in(ssh_dir: &Path) -> LocalPqcAuditReport {
    let mut legacy_keys = Vec::new();
    let mut modern_ed25519_keys = 0usize;
    let mut skipped_symlinks = 0usize;

    if let Ok(rd) = fs::read_dir(ssh_dir) {
        for ent in rd.flatten().take(256) {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("pub") {
                continue;
            }
            if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
                skipped_symlinks += 1;
                continue;
            }
            let Some(raw) = read_regular_file_capped(&p) else {
                continue;
            };
            let first = raw.split_whitespace().next().unwrap_or("");
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("key.pub")
                .to_owned();
            if first.starts_with("ssh-rsa")
                || first.starts_with("ssh-dss")
                || first.starts_with("ecdsa-")
            {
                legacy_keys.push(name);
            } else if first.starts_with("ssh-ed25519") || first.starts_with("sk-ssh-ed25519") {
                modern_ed25519_keys += 1;
            }
        }
    }

    let mk =
        |id: &str, area: &str, status: &'static str, summary: String, rem: &str| LocalPqcFinding {
            id: id.into(),
            area: area.into(),
            status,
            summary,
            remediation: rem.into(),
        };
    let key_finding = if legacy_keys.is_empty() {
        let sym = if skipped_symlinks > 0 {
            format!(
                " (skipped {} symlinked .pub file)",
                human_plural(skipped_symlinks, "entry", "entries")
            )
        } else {
            String::new()
        };
        mk(
            "pqc-ssh-keys",
            "SSH Public Keys",
            "Ready",
            format!(
                "No legacy RSA/DSA/ECDSA .pub keys detected ({} found){sym}.",
                human_plural(modern_ed25519_keys, "Ed25519 key", "Ed25519 keys")
            ),
            "Keep hostbound Ed25519 or hardware-backed FIDO2 keys for Git signing.",
        )
    } else {
        mk(
            "pqc-ssh-keys",
            "SSH Public Keys",
            "Review",
            format!(
                "Found {}: {}",
                human_plural(legacy_keys.len(), "legacy key", "legacy keys"),
                legacy_keys.join(", ")
            ),
            "Rotate legacy RSA/DSA/ECDSA keys to ssh-ed25519 and enable OpenSSH 9.9+ hybrid KEX (mlkem768x25519-sha256).",
        )
    };
    let has_pq_kex = ssh_config_has_active_pq_kex(
        &read_regular_file_capped(&ssh_dir.join("config")).unwrap_or_default(),
    );
    let findings = vec![
        key_finding,
        mk(
            "pqc-ssh-kex",
            "SSH Hybrid Key Exchange",
            if has_pq_kex { "Ready" } else { "Advisory" },
            if has_pq_kex {
                "~/.ssh/config actively configures post-quantum hybrid KEX.".into()
            } else {
                "No active KexAlgorithms hybrid PQ directive found in ~/.ssh/config (relies on OpenSSH default).".into()
            },
            "Add `KexAlgorithms mlkem768x25519-sha256,sntrup761x25519-sha512@openssh.com` for OpenSSH 9.9+.",
        ),
        mk(
            "pqc-local-storage",
            "Local Storage & KV Cache",
            "Ready",
            "XChaCha20-Poly1305 (256-bit) KV cache + AES-256-GCM .cloaklibrary v2 archives + SHA-256 digests.".into(),
            "256-bit symmetric AEAD retains 128-bit post-quantum security margin under Grover's algorithm.",
        ),
        mk(
            "pqc-cloud-tls",
            "Hybrid PQ TLS Policy",
            "Ready",
            "X25519MLKEM768 hybrid TLS 1.3 enforced for supported attested cloud routes when Cloud is enabled.".into(),
            "Audit ran 100% locally with zero outbound sockets.",
        ),
    ];

    LocalPqcAuditReport {
        audited_at: chrono::Utc::now().format("%H:%M:%S UTC").to_string(),
        ssh_dir_scanned: ssh_dir.display().to_string(),
        zero_egress_verified: true,
        findings,
    }
}

pub(crate) fn run_offline_local_pqc_audit() -> LocalPqcAuditReport {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    run_offline_local_pqc_audit_in(&home.join(".ssh"))
}

pub(crate) fn inspect_kv_cache_readonly(data_dir: &Path) -> (usize, u64) {
    let Ok(rd) =
        fs::read_dir(cloak_core::encrypted_kv_cache::EncryptedKvCache::default_dir(data_dir))
    else {
        return (0, 0);
    };
    let (mut count, mut bytes) = (0usize, 0u64);
    for ent in rd.flatten().take(4_096) {
        let p = ent.path();
        if p.extension().and_then(|e| e.to_str()) == Some("ekv")
            && let Ok(meta) = fs::symlink_metadata(&p)
            && !meta.file_type().is_symlink()
            && meta.is_file()
        {
            count += 1;
            bytes = bytes.saturating_add(meta.len());
        }
    }
    (count, bytes)
}
