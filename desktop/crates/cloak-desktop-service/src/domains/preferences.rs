//! Host-owned AI Profile & Onefold v0.2.3 Portable Preferences domain methods on `DesktopService`.

use chrono::Utc;
use cloak_core::ai_profile::AiProfileCategory;
use cloak_core::privacy_shield::PrivacyShield;
use cloak_preferences::model::{MAX_GUIDE_BODY_BYTES, MAX_SHORT_PREFERENCE_CHARS};
use cloak_preferences::{
    GuideSource, OmitReason, OnefoldImportPreview, PreferenceGuide, PreferenceItem,
    PreferenceScope, PreferenceSource, PreferenceStatus, PreferencesDocument, PreferencesError,
    PreferencesPreview, RemovePlanPreview, RemoveResult, ResolutionDestination, ResolveRequest,
    ResolvedPreferences, ShareApplyResult, ShareCheckReport, SharePlanPreview, ShareTargetApp,
    accept_onefold_import, apply_remove_plan, apply_share_plan, check_shared_targets,
    inspect_onefold_folder_readonly, plan_remove_targets, plan_share_to_apps, preview_preferences,
    resolve_preferences,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use uuid::Uuid;

use crate::domains::types::ServiceError;
use crate::preferences::{
    JUNIPER_REVOKED_NOTICE, JuniperAgentRun, JuniperProjectFixture, apply_juniper_run_patch,
    execute_juniper_pottery_check,
};
use crate::service::DesktopService;

/// Maximum characters preserved in Rust `AiProfileStore` records without truncation.
pub const MAX_RUST_PROFILE_ENTRY_CHARS: usize = 1_200;

/// Session-only preference ("Just this chat") kept strictly in process memory, never persisted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EphemeralChatPreference {
    pub id: Uuid,
    pub text: String,
    pub created_at: String,
}

/// Editable proposal produced by deliberate capture ("Remember that I want the change first").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliberateCaptureProposal {
    pub candidate: Option<PreferenceItem>,
    pub long_guide: Option<PreferenceGuide>,
    pub proposed_text: String,
    pub char_count: usize,
    pub storage_tier: &'static str,
    pub looks_like_project_fact: bool,
    pub project_fact_warning: Option<String>,
}

/// Outcome of lossless preference storage across Swift 500-char and Rust 1,200-char records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LosslessSaveOutcome {
    ShortItem(PreferenceItem),
    LongGuide(PreferenceGuide),
}

/// Conflict or boundary notice identified during read-only Onefold folder inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnefoldConflictItem {
    pub kind: String,
    pub target: String,
    pub detail: String,
}

/// Read-only Onefold v0.2.3 folder preview augmented with live conflict & boundary checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnefoldImportPreviewWithConflicts {
    pub preview: OnefoldImportPreview,
    pub conflicts: Vec<OnefoldConflictItem>,
    pub standalone_pi_notice: String,
    pub read_only_verified: bool,
}

/// Immediate revocation result across runs, caches, ephemeral chat notes, and pending shares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevocationReport {
    pub new_revision_counter: u64,
    pub revoked_revisions_count: usize,
    pub cleared_ephemeral_count: usize,
    pub invalidated_juniper_run: bool,
    pub invalidated_share_plan: bool,
    pub notice: String,
}

/// Plain-English provenance row distinguishing Included vs Available vs Excluded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvenanceRow {
    pub id: String,
    pub label: String,
    pub text_preview: String,
    pub source_label: String,
    pub reason_detail: String,
    pub bytes: usize,
}

/// Plain-English 3-bucket provenance report for AI Profile & `Chat -> Details -> Preferences used`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferenceProvenanceReport {
    pub destination_label: String,
    pub personalization_active: bool,
    pub revision: String,
    pub estimated_bytes: usize,
    pub budget_bytes: usize,
    pub estimated_tokens: usize,
    pub included: Vec<ProvenanceRow>,
    pub available: Vec<ProvenanceRow>,
    pub excluded: Vec<ProvenanceRow>,
    pub warnings: Vec<String>,
}

fn ephemeral_store() -> &'static Mutex<BTreeMap<PathBuf, Vec<EphemeralChatPreference>>> {
    static STORE: OnceLock<Mutex<BTreeMap<PathBuf, Vec<EphemeralChatPreference>>>> =
        OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn strip_capture_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    const PREFIXES: &[&str] = &[
        "please remember that ",
        "always remember that ",
        "remember that ",
        "please remember to ",
        "always remember to ",
        "remember to ",
        "remember: ",
        "remember ",
        "note that ",
    ];
    for p in PREFIXES {
        if lower.starts_with(p) {
            let rest = trimmed[p.len()..].trim();
            if !rest.is_empty() {
                let mut chars = rest.chars();
                if let Some(first) = chars.next() {
                    return format!("{}{}", first.to_uppercase(), chars.as_str());
                }
            }
        }
    }
    trimmed.to_owned()
}

fn detect_project_or_oneoff_fact(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let has_clock_time = lower.contains(" am")
        || lower.contains(" pm")
        || lower.contains(":00")
        || lower.contains(":30");
    let has_event_or_customer = [
        "workshop",
        "rsvp",
        "customer",
        "client list",
        "invoice",
        "tomorrow",
        "today only",
        "just once",
        "for this one",
        "deadline",
        "meeting at",
        "saturday",
        "sunday",
    ]
    .iter()
    .any(|kw| lower.contains(kw));
    if has_clock_time || has_event_or_customer {
        return Some(
            concat!(
                "This looks like a project detail, event time, or one-off instruction. ",
                "Keep project facts in your project folder or choose 'Just this chat' ",
                "instead of saving a standing preference."
            )
            .to_owned(),
        );
    }
    None
}

fn normalize_ws_lower(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

impl DesktopService {
    pub fn preferences_snapshot(&self) -> PreferencesDocument {
        self.inner.lock().expect("service lock").preferences.clone()
    }

    pub fn disposable_apps_home(&self) -> PathBuf {
        self.inner
            .lock()
            .expect("service lock")
            .disposable_apps_home
            .clone()
    }

    pub fn cloak_onefold_data_dir(&self) -> PathBuf {
        self.inner
            .lock()
            .expect("service lock")
            .cloak_onefold_data_dir
            .clone()
    }

    pub fn juniper_project(&self) -> JuniperProjectFixture {
        self.inner
            .lock()
            .expect("service lock")
            .juniper_project
            .clone()
    }

    pub fn last_juniper_run(&self) -> Option<JuniperAgentRun> {
        self.inner
            .lock()
            .expect("service lock")
            .last_juniper_run
            .clone()
    }

    /// Approves a pending candidate preference with optional user-edited text.
    /// Saving a Cloak preference NEVER touches any external coding-app files!
    pub fn save_candidate_preference(
        &self,
        id: Uuid,
        edited_text: Option<&str>,
    ) -> Result<PreferenceItem, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = g.preferences.approve_item_with_text(id, edited_text)?;
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(item)
    }

    pub fn dismiss_candidate_preference(&self, id: Uuid) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.dismiss_item(id)?;
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    /// Deliberate capture: turns an explicit utterance ("Remember that I want the change first")
    /// into a reviewable pending proposal without saving automatically.
    ///
    /// Preserves Swift 500-char short items AND Rust 1,200-char long entries losslessly!
    pub fn propose_preference_from_utterance(
        &self,
        utterance: &str,
        conversation_label: &str,
    ) -> Result<DeliberateCaptureProposal, ServiceError> {
        let cleaned = strip_capture_prefix(utterance);
        let scrubbed = PrivacyShield::scrub_secrets(&cleaned)
            .0
            .replace("\r\n", "\n")
            .trim()
            .to_owned();
        if scrubbed.is_empty() {
            return Err(PreferencesError::EmptyText.into());
        }
        if scrubbed.len() > MAX_GUIDE_BODY_BYTES {
            return Err(PreferencesError::InvalidGuide(format!(
                "preference exceeds maximum size of {MAX_GUIDE_BODY_BYTES} bytes"
            ))
            .into());
        }
        let char_count = scrubbed.chars().count();
        let project_fact_warning = detect_project_or_oneoff_fact(&scrubbed);
        let looks_like_project_fact = project_fact_warning.is_some();

        let mut g = self.inner.lock().expect("service lock");
        if char_count <= MAX_SHORT_PREFERENCE_CHARS {
            let candidate = PreferenceItem::new_candidate(
                AiProfileCategory::HowIWork,
                &scrubbed,
                PreferenceScope::OnThisDeviceCloakAgent,
                PreferenceSource::SuggestedFromChat {
                    conversation_label: conversation_label.to_owned(),
                },
            )?;
            g.preferences.add_or_update_item(candidate.clone());
            g.pending_share_plan = None;
            g.ledger.save_preferences(&g.preferences)?;
            Ok(DeliberateCaptureProposal {
                candidate: Some(candidate),
                long_guide: None,
                proposed_text: scrubbed,
                char_count,
                storage_tier: "Short preference (<= 500 chars · Swift & Rust compatible)",
                looks_like_project_fact,
                project_fact_warning,
            })
        } else {
            // Preserve 501..=1,200-char Rust profile records (and longer guides) losslessly!
            let guide = build_lossless_guide(
                &scrubbed,
                AiProfileCategory::HowIWork,
                PreferenceScope::OnThisDeviceCloakAgent,
                PreferenceStatus::Pending,
            );
            g.preferences.upsert_guide(guide.clone());
            g.pending_share_plan = None;
            g.ledger.save_preferences(&g.preferences)?;
            let storage_tier = if char_count <= MAX_RUST_PROFILE_ENTRY_CHARS {
                "Long AI Profile record (501–1,200 chars · kept whole without truncation)"
            } else {
                "Optional Guide (> 1,200 chars · kept whole in separate protected storage)"
            };
            Ok(DeliberateCaptureProposal {
                candidate: None,
                long_guide: Some(guide),
                proposed_text: scrubbed,
                char_count,
                storage_tier,
                looks_like_project_fact,
                project_fact_warning,
            })
        }
    }

    /// Saves an approved entry losslessly across Swift 500-char and Rust 1,200-char boundaries.
    pub fn add_lossless_preference(
        &self,
        category: AiProfileCategory,
        text: &str,
        scope: PreferenceScope,
    ) -> Result<LosslessSaveOutcome, ServiceError> {
        let scrubbed = PrivacyShield::scrub_secrets(text)
            .0
            .replace("\r\n", "\n")
            .trim()
            .to_owned();
        if scrubbed.is_empty() {
            return Err(PreferencesError::EmptyText.into());
        }
        if scrubbed.len() > MAX_GUIDE_BODY_BYTES {
            return Err(PreferencesError::InvalidGuide(format!(
                "preference exceeds maximum size of {MAX_GUIDE_BODY_BYTES} bytes"
            ))
            .into());
        }
        let mut g = self.inner.lock().expect("service lock");
        let outcome = if scrubbed.chars().count() <= MAX_SHORT_PREFERENCE_CHARS {
            let item =
                PreferenceItem::new_approved(category, &scrubbed, scope, PreferenceSource::Manual)?;
            g.preferences.add_or_update_item(item.clone());
            LosslessSaveOutcome::ShortItem(item)
        } else {
            let guide =
                build_lossless_guide(&scrubbed, category, scope, PreferenceStatus::Approved);
            g.preferences.upsert_guide(guide.clone());
            LosslessSaveOutcome::LongGuide(guide)
        };
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(outcome)
    }

    /// Saves a session-only preference ("Just this chat") in memory ONLY — never persisted on disk.
    pub fn save_just_this_chat_preference(
        &self,
        text: &str,
        dismiss_candidate_id: Option<Uuid>,
    ) -> Result<EphemeralChatPreference, ServiceError> {
        let scrubbed = PrivacyShield::scrub_secrets(text)
            .0
            .replace("\r\n", "\n")
            .trim()
            .to_owned();
        if scrubbed.is_empty() {
            return Err(PreferencesError::EmptyText.into());
        }
        let db_path = {
            let mut g = self.inner.lock().expect("service lock");
            if let Some(cand_id) = dismiss_candidate_id {
                let _ = g.preferences.dismiss_item(cand_id);
                let _ = g.ledger.save_preferences(&g.preferences);
            }
            g.db_path.clone()
        };
        let entry = EphemeralChatPreference {
            id: Uuid::new_v4(),
            text: scrubbed,
            created_at: Utc::now().format("%H:%M:%S").to_string(),
        };
        let mut map = ephemeral_store().lock().unwrap_or_else(|e| e.into_inner());
        map.entry(db_path).or_default().push(entry.clone());
        Ok(entry)
    }

    /// Strictly read-only listing of ephemeral "Just this chat" preferences.
    pub fn ephemeral_chat_preferences(&self) -> Vec<EphemeralChatPreference> {
        let db_path = self.inner.lock().expect("service lock").db_path.clone();
        let map = ephemeral_store().lock().unwrap_or_else(|e| e.into_inner());
        map.get(&db_path).cloned().unwrap_or_default()
    }

    pub fn remove_ephemeral_chat_preference(&self, id: Uuid) {
        let db_path = self.inner.lock().expect("service lock").db_path.clone();
        let mut map = ephemeral_store().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(items) = map.get_mut(&db_path) {
            items.retain(|e| e.id != id);
        }
    }

    pub fn add_manual_preference(
        &self,
        category: AiProfileCategory,
        text: &str,
        scope: PreferenceScope,
    ) -> Result<PreferenceItem, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = PreferenceItem::new_approved(category, text, scope, PreferenceSource::Manual)?;
        g.preferences.add_or_update_item(item.clone());
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(item)
    }

    pub fn add_candidate_preference(
        &self,
        category: AiProfileCategory,
        text: &str,
        scope: PreferenceScope,
        conversation_label: &str,
    ) -> Result<PreferenceItem, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = PreferenceItem::new_candidate(
            category,
            text,
            scope,
            PreferenceSource::SuggestedFromChat {
                conversation_label: conversation_label.to_owned(),
            },
        )?;
        g.preferences.add_or_update_item(item.clone());
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(item)
    }

    pub fn set_preference_enabled(&self, id: Uuid, enabled: bool) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.set_item_enabled(id, enabled)?;
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    /// Field-scoped mutation for Chat personalization toggle (avoids stale read-modify-write).
    pub fn set_chat_personalization_enabled(&self, enabled: bool) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.chat_personalization_enabled = enabled;
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    /// Field-scoped mutation for Local Agent personalization toggle (avoids stale read-modify-write).
    pub fn set_agent_personalization_enabled(&self, enabled: bool) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.agent_personalization_enabled = enabled;
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    /// Field-scoped mutation for an AI Profile category toggle.
    pub fn set_preference_category_enabled(
        &self,
        category: AiProfileCategory,
        enabled: bool,
    ) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        if enabled {
            g.preferences.enabled_categories.insert(category);
        } else {
            g.preferences.enabled_categories.remove(&category);
        }
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    /// Field-scoped scope toggle for a saved preference item.
    pub fn set_preference_item_scope(
        &self,
        id: Uuid,
        scope: PreferenceScope,
        allowed: bool,
    ) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = g
            .preferences
            .items
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or_else(|| PreferencesError::NotFound(id.to_string()))?;
        if allowed {
            item.scopes.insert(scope);
        } else {
            item.scopes.remove(&scope);
            if scope == PreferenceScope::ShareableExternal {
                item.approved_share_targets.clear();
            }
        }
        item.updated_at = Utc::now();
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    /// Deletes a saved preference item and invalidates any stale share plans.
    pub fn delete_preference_item(&self, id: Uuid) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let before = g.preferences.items.len();
        g.preferences.items.retain(|i| i.id != id);
        if g.preferences.items.len() == before {
            return Err(PreferencesError::NotFound(id.to_string()).into());
        }
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    /// Field-scoped enable/disable toggle for an optional guide.
    pub fn set_guide_enabled(&self, id: &str, enabled: bool) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let guide = g
            .preferences
            .guides
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| PreferencesError::NotFound(id.to_owned()))?;
        guide.enabled = enabled;
        guide.updated_at = Utc::now();
        if !enabled && g.preferences.active_agent_guide_id.as_deref() == Some(id) {
            g.preferences.active_agent_guide_id = None;
        }
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn set_personalization_toggles(
        &self,
        chat_enabled: bool,
        agent_enabled: bool,
    ) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.chat_personalization_enabled = chat_enabled;
        g.preferences.agent_personalization_enabled = agent_enabled;
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn set_active_agent_guide(&self, guide_id: Option<String>) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.active_agent_guide_id = guide_id;
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn approve_guide(&self, id: &str) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.approve_guide(id)?;
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn dismiss_guide(&self, id: &str) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.dismiss_guide(id)?;
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn set_preference_share_target(
        &self,
        id: Uuid,
        app: ShareTargetApp,
        allowed: bool,
    ) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = g
            .preferences
            .items
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or_else(|| PreferencesError::NotFound(id.to_string()))?;
        if allowed {
            item.scopes.insert(PreferenceScope::ShareableExternal);
            item.approved_share_targets.insert(app);
        } else {
            item.approved_share_targets.remove(&app);
            if item.approved_share_targets.is_empty() {
                item.scopes.remove(&PreferenceScope::ShareableExternal);
            }
        }
        item.updated_at = Utc::now();
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn preview_preferences_for(
        &self,
        req: &ResolveRequest,
    ) -> Result<PreferencesPreview, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(preview_preferences(&g.preferences, req)?)
    }

    pub fn resolve_preferences_for(
        &self,
        req: &ResolveRequest,
    ) -> Result<ResolvedPreferences, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(resolve_preferences(&g.preferences, req)?)
    }

    /// Strictly read-only plain-English provenance report ("included in this request" vs
    /// "available" vs "excluded") for `Local -> AI Profile` and `Chat -> Details -> Preferences used`.
    pub fn provenance_breakdown(
        &self,
        req: &ResolveRequest,
    ) -> Result<PreferenceProvenanceReport, ServiceError> {
        let (doc, db_path) = {
            let g = self.inner.lock().expect("service lock");
            (g.preferences.clone(), g.db_path.clone())
        };
        let resolved = resolve_preferences(&doc, req)?;
        let mut included: Vec<ProvenanceRow> = resolved
            .selected_items
            .iter()
            .map(|e| ProvenanceRow {
                id: e.id.clone(),
                label: e.label.clone(),
                text_preview: e.text.clone(),
                source_label: e.source_label.clone(),
                reason_detail: if e.kind == "guide" {
                    "Included in this request as selected optional guide (relevance only; never grants tool authority).".into()
                } else {
                    "Included in this request (approved, enabled, within budget).".into()
                },
                bytes: e.bytes,
            })
            .collect();

        if req.destination == ResolutionDestination::LocalChat {
            let map = ephemeral_store().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ephemerals) = map.get(&db_path) {
                for ep in ephemerals {
                    included.push(ProvenanceRow {
                        id: format!("chat-only:{}", ep.id),
                        label: "Just this chat".into(),
                        text_preview: ep.text.clone(),
                        source_label: format!(
                            "Session only · {} (not saved to disk)",
                            ep.created_at
                        ),
                        reason_detail: "Included for this chat session only.".into(),
                        bytes: ep.text.len(),
                    });
                }
            }
        }

        let mut available = Vec::new();
        let mut excluded = Vec::new();
        for om in &resolved.omitted_items {
            let text_preview = lookup_text_for_id(&doc, &om.id).unwrap_or_default();
            let row = ProvenanceRow {
                id: om.id.clone(),
                label: om.label.clone(),
                text_preview,
                source_label: lookup_source_for_id(&doc, &om.id),
                reason_detail: om.detail.clone(),
                bytes: 0,
            };
            match om.reason {
                OmitReason::GuideNotSelected | OmitReason::ScopeExcluded => available.push(row),
                OmitReason::PersonalizationOff
                | OmitReason::Disabled
                | OmitReason::PendingApproval
                | OmitReason::Dismissed
                | OmitReason::CategoryExcludedByDefault
                | OmitReason::SecretBlocked
                | OmitReason::DuplicateOfExistingContext
                | OmitReason::BudgetExceeded => excluded.push(row),
            }
        }

        let destination_label = match req.destination {
            ResolutionDestination::LocalCloakAgent => "Local Cloak Agent".into(),
            ResolutionDestination::LocalChat => "Local Chat".into(),
        };

        Ok(PreferenceProvenanceReport {
            destination_label,
            personalization_active: resolved.personalization_active,
            revision: resolved.revision,
            estimated_bytes: resolved.estimated_bytes,
            budget_bytes: req.budget_bytes,
            estimated_tokens: resolved.estimated_tokens,
            included,
            available,
            excluded,
            warnings: resolved.warnings,
        })
    }

    /// Runs the two-tool (`read_file` + `propose_patch`) Juniper Pottery check without ever
    /// auto-writing files.
    pub fn run_juniper_pottery_check(
        &self,
        req_override: Option<ResolveRequest>,
    ) -> Result<JuniperAgentRun, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let req = req_override.unwrap_or_else(|| {
            ResolveRequest::for_local_agent(g.preferences.active_agent_guide_id.clone())
        });
        let run = execute_juniper_pottery_check(&g.preferences, &g.juniper_project, &req)?;
        g.last_juniper_run = Some(run.clone());
        Ok(run)
    }

    /// Explicitly applies the proposed Juniper Pottery patch after verifying revision and file hash.
    pub fn apply_juniper_patch(
        &self,
        run_id: &str,
        expected_revision: &str,
    ) -> Result<JuniperAgentRun, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let Some(mut run) = g.last_juniper_run.clone() else {
            return Err(ServiceError::NotFound(run_id.to_owned()));
        };
        if run.run_id != run_id {
            return Err(ServiceError::NotFound(run_id.to_owned()));
        }
        let prefs = g.preferences.clone();
        apply_juniper_run_patch(&prefs, &mut g.juniper_project, &mut run, expected_revision)?;
        g.last_juniper_run = Some(run.clone());
        Ok(run)
    }

    /// Revokes the active agent run's preference revision, invalidates any pending patch, and
    /// blocks resume with the old revision ("Changes apply to new conversations.").
    pub fn revoke_active_agent_preferences(
        &self,
        run_id: &str,
    ) -> Result<JuniperAgentRun, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let Some(mut run) = g.last_juniper_run.clone() else {
            return Err(ServiceError::NotFound(run_id.to_owned()));
        };
        if run.run_id != run_id {
            return Err(ServiceError::NotFound(run_id.to_owned()));
        }
        g.preferences.revoke_revision(run.pinned_revision.clone());
        g.preferences.agent_personalization_enabled = false;
        g.pending_share_plan = None;
        let new_rev = g.preferences.revision_counter;
        g.workspace_agent.enforce_preference_revocation(new_rev);
        g.ledger.save_preferences(&g.preferences)?;
        let db_path = g.db_path.clone();
        run.patch_invalidated = true;
        run.revoked = true;
        run.notice = Some(JUNIPER_REVOKED_NOTICE.to_owned());
        g.last_juniper_run = Some(run.clone());
        drop(g);
        let mut map = ephemeral_store().lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&db_path);
        Ok(run)
    }

    /// Immediate global preference revocation: invalidates active runs, derived caches,
    /// ephemeral session notes, pending Juniper patches, and staged share plans.
    pub fn revoke_all_active_preferences(
        &self,
        reason: &str,
    ) -> Result<RevocationReport, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let mut revoked_count = 0usize;
        for req in [
            ResolveRequest::for_local_agent(g.preferences.active_agent_guide_id.clone()),
            ResolveRequest::for_local_chat(),
        ] {
            if let Ok(res) = resolve_preferences(&g.preferences, &req) {
                g.preferences.revoke_revision(res.revision);
                revoked_count += 1;
            }
        }
        let mut invalidated_juniper_run = false;
        if let Some(mut run) = g.last_juniper_run.clone() {
            g.preferences.revoke_revision(run.pinned_revision.clone());
            run.patch_invalidated = true;
            run.revoked = true;
            run.notice = Some(JUNIPER_REVOKED_NOTICE.to_owned());
            g.last_juniper_run = Some(run);
            invalidated_juniper_run = true;
            revoked_count += 1;
        }
        g.preferences.agent_personalization_enabled = false;
        let invalidated_share_plan = g.pending_share_plan.take().is_some();
        let new_rev = g.preferences.revision_counter;
        g.workspace_agent.enforce_preference_revocation(new_rev);
        g.ledger.save_preferences(&g.preferences)?;
        let db_path = g.db_path.clone();
        drop(g);

        let cleared_ephemeral_count = {
            let mut map = ephemeral_store().lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&db_path).map_or(0, |v| v.len())
        };

        let why = if reason.trim().is_empty() {
            "Revoked active preferences."
        } else {
            reason.trim()
        };
        Ok(RevocationReport {
            new_revision_counter: new_rev,
            revoked_revisions_count: revoked_count,
            cleared_ephemeral_count,
            invalidated_juniper_run,
            invalidated_share_plan,
            notice: format!(
                "{why} Active runs and caches were invalidated (rev {new_rev}). \
                 Changes apply to new conversations; revocation cannot retract copies \
                 already saved in another app."
            ),
        })
    }

    /// Host-only read-only Onefold folder inspection (never auto-discovers `$HOME`).
    pub fn inspect_onefold_folder(
        &self,
        explicit_home_dir: &Path,
        explicit_config_dir: &Path,
        explicit_data_dir: &Path,
        explicit_t3_dir: &Path,
    ) -> Result<OnefoldImportPreview, ServiceError> {
        Ok(inspect_onefold_folder_readonly(
            explicit_home_dir,
            explicit_config_dir,
            explicit_data_dir,
            explicit_t3_dir,
        )?)
    }

    /// Strictly read-only Onefold v0.2.3 folder preview for a user-selected directory.
    ///
    /// Never writes external instruction files, never installs the Onefold CLI, never runs T3
    /// discovery, and surfaces resolved layers, conflicts, excluded references, and Pi boundaries.
    pub fn inspect_onefold_folder_root(
        &self,
        folder: &Path,
    ) -> Result<OnefoldImportPreviewWithConflicts, ServiceError> {
        if !folder.is_dir() {
            return Err(PreferencesError::Onefold(format!(
                "Selected Onefold folder does not exist or is not a directory: {}",
                folder.display()
            ))
            .into());
        }
        let (doc, isolated_root) = {
            let g = self.inner.lock().expect("service lock");
            (
                g.preferences.clone(),
                g.cloak_onefold_data_dir.join("readonly_probe_isolated"),
            )
        };
        let preview = inspect_onefold_folder_readonly(
            &isolated_root.join("home"),
            folder,
            &isolated_root.join("data"),
            &isolated_root.join("t3_disabled"),
        )?;

        let mut conflicts = Vec::new();
        for frag in &preview.core_fragments {
            for line in frag.text.lines() {
                let clean = line.trim().trim_start_matches(['-', '*', '•']).trim();
                if clean.is_empty() || clean.starts_with('#') {
                    continue;
                }
                let norm = normalize_ws_lower(clean);
                if doc
                    .items
                    .iter()
                    .any(|e| normalize_ws_lower(&e.text) == norm)
                {
                    conflicts.push(OnefoldConflictItem {
                        kind: "duplicate_core".into(),
                        target: frag.layer_label.clone(),
                        detail: format!(
                            "Already exists locally (skipped cleanly on import): {}",
                            clean.chars().take(72).collect::<String>()
                        ),
                    });
                }
            }
        }
        for cand in &preview.guide_candidates {
            if let Some(existing) = doc.guides.iter().find(|g| g.id == cand.id) {
                let same_source = matches!(
                    &existing.source,
                    GuideSource::OnefoldLocalCopy { original_path, .. }
                        if original_path == &cand.source_path
                );
                if same_source && existing.body_sha256 != cand.sha256 {
                    conflicts.push(OnefoldConflictItem {
                        kind: "upstream_changed".into(),
                        target: cand.id.clone(),
                        detail: "Upstream file changed since last import — will stage as Pending for fresh review.".into(),
                    });
                } else if !same_source {
                    conflicts.push(OnefoldConflictItem {
                        kind: "id_collision".into(),
                        target: cand.id.clone(),
                        detail: "Matches an existing local guide ID — import keeps BOTH under a separate ID.".into(),
                    });
                }
            }
            if !cand.restricted_runtimes.is_empty() {
                conflicts.push(OnefoldConflictItem {
                    kind: "runtime_scoped".into(),
                    target: cand.id.clone(),
                    detail: format!(
                        "Scoped to external runtime(s) ({}) — excluded unless explicitly selected as a local copy.",
                        cand.restricted_runtimes.join(", ")
                    ),
                });
            }
        }
        if preview.excluded_references_count > 0 {
            conflicts.push(OnefoldConflictItem {
                kind: "references_excluded".into(),
                target: "references/".into(),
                detail: format!(
                    "{} reference file(s) excluded by default for safety.",
                    preview.excluded_references_count
                ),
            });
        }

        Ok(OnefoldImportPreviewWithConflicts {
            preview,
            conflicts,
            standalone_pi_notice: concat!(
                "Onefold v0.2.3 read-only import: standalone Pi targets never grant access ",
                "to embedded Nanocode. Cloak never writes external instruction files or ",
                "installs the Onefold CLI."
            )
            .to_owned(),
            read_only_verified: true,
        })
    }

    pub fn accept_onefold_import(
        &self,
        preview: &OnefoldImportPreview,
        selected_core_indices: &BTreeSet<usize>,
        selected_guide_ids: &BTreeSet<String>,
        auto_approve: bool,
    ) -> Result<(usize, usize), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let counts = accept_onefold_import(
            &mut g.preferences,
            preview,
            selected_core_indices,
            selected_guide_ids,
            auto_approve,
        )?;
        g.pending_share_plan = None;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(counts)
    }

    /// Host-only preview for sharing approved preferences to external apps in the isolated home.
    pub fn plan_external_share(
        &self,
        target_apps: &[ShareTargetApp],
    ) -> Result<SharePlanPreview, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let pending = plan_share_to_apps(
            &g.preferences,
            target_apps,
            &g.disposable_apps_home,
            &g.cloak_onefold_data_dir,
        )?;
        let preview = pending.preview.clone();
        g.pending_share_plan = Some(pending);
        Ok(preview)
    }

    pub fn apply_external_share(
        &self,
        plan_id: &str,
        expected_digest: &str,
        owner_approved: bool,
    ) -> Result<ShareApplyResult, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let Some(pending) = g.pending_share_plan.take() else {
            return Err(PreferencesError::SharePlanNotFound(plan_id.to_owned()).into());
        };
        if pending.preview.plan_id != plan_id {
            g.pending_share_plan = Some(pending);
            return Err(PreferencesError::SharePlanNotFound(plan_id.to_owned()).into());
        }
        if pending.preview.source_revision_counter != g.preferences.revision_counter {
            return Err(PreferencesError::SharePlanDigestMismatch.into());
        }
        Ok(apply_share_plan(pending, expected_digest, owner_approved)?)
    }

    pub fn check_external_share(&self) -> Result<ShareCheckReport, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(check_shared_targets(
            &g.disposable_apps_home,
            &g.cloak_onefold_data_dir,
        )?)
    }

    pub fn plan_external_remove(&self) -> Result<RemovePlanPreview, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(plan_remove_targets(
            &g.disposable_apps_home,
            &g.cloak_onefold_data_dir,
        )?)
    }

    pub fn apply_external_remove(
        &self,
        owner_approved: bool,
    ) -> Result<RemoveResult, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(apply_remove_plan(
            &g.disposable_apps_home,
            &g.cloak_onefold_data_dir,
            owner_approved,
        )?)
    }
}

fn build_lossless_guide(
    body: &str,
    category: AiProfileCategory,
    scope: PreferenceScope,
    status: PreferenceStatus,
) -> PreferenceGuide {
    let body_sha256 = format!("sha256:{}", hex::encode(Sha256::digest(body.as_bytes())));
    let short_id: String = body_sha256
        .strip_prefix("sha256:")
        .unwrap_or(&body_sha256)
        .chars()
        .take(8)
        .collect();
    let title_preview: String = body
        .lines()
        .next()
        .unwrap_or(category.title())
        .chars()
        .take(48)
        .collect();
    let mut scopes = BTreeSet::new();
    scopes.insert(scope);
    PreferenceGuide {
        id: format!("profile-long-{short_id}"),
        title: format!("{} · {}", category.title(), title_preview),
        when: format!(
            "Saved {} entry ({} chars, preserved losslessly without truncation)",
            category.title(),
            body.chars().count()
        ),
        inline_hint: Some("Preserved whole across Swift 500-char & Rust 1,200-char stores.".into()),
        body: body.to_owned(),
        status,
        enabled: status == PreferenceStatus::Approved,
        scopes,
        approved_share_targets: BTreeSet::new(),
        source: GuideSource::LocalManual,
        body_sha256,
        references_excluded: false,
        updated_at: Utc::now(),
    }
}

fn lookup_text_for_id(doc: &PreferencesDocument, id: &str) -> Option<String> {
    if let Some(gid) = id.strip_prefix("guide:") {
        return doc
            .guides
            .iter()
            .find(|g| g.id == gid)
            .map(|g| g.body.clone());
    }
    doc.items
        .iter()
        .find(|i| i.id.to_string() == id)
        .map(|i| i.text.clone())
}

fn lookup_source_for_id(doc: &PreferencesDocument, id: &str) -> String {
    if let Some(gid) = id.strip_prefix("guide:") {
        if let Some(g) = doc.guides.iter().find(|g| g.id == gid) {
            return match &g.source {
                GuideSource::LocalManual => "Optional guide · Local".into(),
                GuideSource::OnefoldLocalCopy { layer_label, .. } => {
                    format!("Optional guide · Onefold ({layer_label})")
                }
            };
        }
        return "Optional guide".into();
    }
    doc.items
        .iter()
        .find(|i| i.id.to_string() == id)
        .map_or_else(|| "AI Profile".into(), |i| i.source.display_label())
}
