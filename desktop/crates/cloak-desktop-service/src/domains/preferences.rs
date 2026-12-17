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
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use uuid::Uuid;

use crate::domains::types::ServiceError;
use crate::preferences::{
    JUNIPER_REVOKED_NOTICE, JuniperAgentRun, JuniperProjectFixture, apply_juniper_run_patch,
    execute_juniper_pottery_check,
};
use crate::service::{DesktopService, ServiceInner, broadcast_workspace_update};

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

/// Outcome of [`DesktopService::accept_onefold_import_if_unchanged`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OnefoldAcceptOutcome {
    Imported {
        items: usize,
        guides: usize,
    },
    Stale {
        refreshed: Box<OnefoldImportPreviewWithConflicts>,
    },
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

const CHAT_PREFS_HEADER: &str = "Follow these user preferences when answering:\n";

fn chat_note_key_for_thread(g: &ServiceInner, thread_id: &str) -> Option<(String, u64)> {
    g.workspace_agent
        .thread_by_id(thread_id)
        .map(|t| (t.id.clone(), t.thread_generation))
}

pub(crate) fn chat_notes_for_thread(
    g: &ServiceInner,
    thread_id: &str,
) -> Vec<EphemeralChatPreference> {
    let Some(key) = chat_note_key_for_thread(g, thread_id) else {
        return Vec::new();
    };
    g.ephemeral_chat_notes
        .get(&key)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn clear_chat_notes_for_thread(g: &mut ServiceInner, thread_id: &str) {
    g.ephemeral_chat_notes
        .retain(|(tid, _), _| tid != thread_id);
}

pub(crate) fn clear_all_chat_notes(g: &mut ServiceInner) -> usize {
    let cleared: usize = g.ephemeral_chat_notes.values().map(Vec::len).sum();
    g.ephemeral_chat_notes.clear();
    cleared
}

fn formatted_chat_prefs_bytes(items: &[String]) -> usize {
    if items.is_empty() {
        return 0;
    }
    let body: usize = items.iter().map(|p| 2 + p.len()).sum();
    CHAT_PREFS_HEADER.len() + body + items.len().saturating_sub(1)
}

pub(crate) fn partition_chat_notes_for_budget(
    base_items: &[String],
    notes: &[EphemeralChatPreference],
    budget_bytes: usize,
) -> (Vec<EphemeralChatPreference>, Vec<EphemeralChatPreference>) {
    let mut prompt = base_items.to_vec();
    let mut included = Vec::new();
    let mut omitted = Vec::new();
    for note in notes {
        prompt.push(note.text.clone());
        if formatted_chat_prefs_bytes(&prompt) <= budget_bytes {
            included.push(note.clone());
        } else {
            prompt.pop();
            omitted.push(note.clone());
        }
    }
    (included, omitted)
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

fn contains_clock_time(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    for i in 0..bytes.len() {
        // Match HH:MM (e.g. "9:30", "14:00")
        if bytes[i] == b':'
            && i >= 1
            && i + 2 < bytes.len()
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2].is_ascii_digit()
        {
            return true;
        }
        // Match "<digit>[ ]am" or "<digit>[ ]pm" followed by a non-alphanumeric boundary.
        if bytes[i].is_ascii_digit() {
            let mut j = i + 1;
            if j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            if j + 2 <= bytes.len()
                && (&bytes[j..j + 2] == b"am" || &bytes[j..j + 2] == b"pm")
                && (j + 2 == bytes.len() || !bytes[j + 2].is_ascii_alphanumeric())
            {
                return true;
            }
        }
    }
    false
}

fn detect_project_or_oneoff_fact(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let has_clock_time = contains_clock_time(&lower);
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

fn verify_onefold_dir_has_no_escaping_symlinks(folder: &Path) -> Result<(), PreferencesError> {
    let root_meta = std::fs::symlink_metadata(folder)?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(PreferencesError::Onefold(format!(
            "Selected Onefold folder must be a real directory (not a symlink): {}",
            folder.display()
        )));
    }
    let canon_root = std::fs::canonicalize(folder)?;
    let mut stack: Vec<(PathBuf, usize)> = vec![(folder.to_path_buf(), 0)];
    let mut visited = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if depth > 8 || visited > 2_048 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            visited += 1;
            if visited > 2_048 {
                break;
            }
            let p = ent.path();
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                let escapes = std::fs::canonicalize(&p)
                    .map(|target| !target.starts_with(&canon_root))
                    .unwrap_or(true);
                if escapes {
                    return Err(PreferencesError::Onefold(format!(
                        "Refused Onefold folder containing symlink escaping the selected directory: {}",
                        p.display()
                    )));
                }
            } else if meta.is_dir() {
                stack.push((p, depth + 1));
            }
        }
    }
    Ok(())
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

    fn unlocked_preference_session(
        &self,
        action: &str,
    ) -> Result<MutexGuard<'_, ServiceInner>, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        if g.meta.locked {
            return Err(ServiceError::Locked(format!(
                "Unlock Cloak before {action}."
            )));
        }
        Ok(g)
    }

    fn commit_preferences<T>(
        &self,
        mutate: impl FnOnce(&mut PreferencesDocument) -> Result<T, ServiceError>,
    ) -> Result<T, ServiceError> {
        let mut g = self.unlocked_preference_session("updating preferences")?;
        let mut proposed = g.preferences.clone();
        let out = mutate(&mut proposed)?;
        g.ledger.save_preferences(&proposed)?;
        g.preferences = proposed;
        g.pending_share_plan = None;
        broadcast_workspace_update(&mut g, None);
        Ok(out)
    }

    fn commit_rev(
        &self,
        mutate: impl FnOnce(&mut PreferencesDocument) -> Result<(), ServiceError>,
    ) -> Result<(), ServiceError> {
        self.commit_preferences(|p| {
            mutate(p)?;
            p.revision_counter = p.revision_counter.saturating_add(1);
            Ok(())
        })
    }

    /// Approves a pending candidate preference with optional user-edited text.
    /// Saving a Cloak preference NEVER touches any external coding-app files!
    pub fn save_candidate_preference(
        &self,
        id: Uuid,
        edited_text: Option<&str>,
    ) -> Result<PreferenceItem, ServiceError> {
        self.commit_preferences(|p| Ok(p.approve_item_with_text(id, edited_text)?))
    }

    /// Atomically saves a pending candidate preference for Local Cloak Agent (preserving >500-char
    /// edits losslessly as a full-length guide while dismissing the short candidate) and enables
    /// agent personalization in a single persisted write.
    pub fn save_pending_candidate_for_agent(
        &self,
        id: Uuid,
        edited_text: &str,
    ) -> Result<LosslessSaveOutcome, ServiceError> {
        let scrubbed = scrub_and_validate_text(edited_text, "preference")?;
        self.commit_preferences(|proposed| {
            let outcome = if scrubbed.chars().count() <= MAX_SHORT_PREFERENCE_CHARS {
                let item = proposed.approve_item_with_text(id, Some(&scrubbed))?;
                LosslessSaveOutcome::ShortItem(item)
            } else {
                let guide = build_lossless_guide(
                    &scrubbed,
                    AiProfileCategory::HowIWork,
                    PreferenceScope::OnThisDeviceCloakAgent,
                    PreferenceStatus::Approved,
                );
                proposed.dismiss_item(id)?;
                proposed.upsert_guide(guide.clone());
                LosslessSaveOutcome::LongGuide(guide)
            };
            proposed.agent_personalization_enabled = true;
            Ok(outcome)
        })
    }

    pub fn dismiss_candidate_preference(&self, id: Uuid) -> Result<(), ServiceError> {
        self.commit_preferences(|p| Ok(p.dismiss_item(id)?))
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
        let scrubbed = scrub_and_validate_text(&cleaned, "preference")?;
        let char_count = scrubbed.chars().count();
        let project_fact_warning = detect_project_or_oneoff_fact(&scrubbed);
        let looks_like_project_fact = project_fact_warning.is_some();

        self.commit_preferences(|proposed| {
            if char_count <= MAX_SHORT_PREFERENCE_CHARS {
                let candidate = PreferenceItem::new_candidate(
                    AiProfileCategory::HowIWork,
                    &scrubbed,
                    PreferenceScope::OnThisDeviceCloakAgent,
                    PreferenceSource::SuggestedFromChat {
                        conversation_label: conversation_label.to_owned(),
                    },
                )?;
                proposed.add_or_update_item(candidate.clone());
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
                proposed.upsert_guide(guide.clone());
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
        })
    }

    /// Saves a session-only preference ("Just this chat") in memory ONLY — never persisted on disk.
    pub fn save_just_this_chat_preference(
        &self,
        text: &str,
        dismiss_candidate_id: Option<Uuid>,
    ) -> Result<EphemeralChatPreference, ServiceError> {
        let tid = self
            .inner
            .lock()
            .expect("service lock")
            .workspace_agent
            .active_thread_id
            .clone();
        self.save_just_this_chat_preference_for_thread(&tid, text, dismiss_candidate_id)
    }

    /// Saves a session-only preference scoped strictly to `(thread_id, thread_generation)` in RAM.
    pub fn save_just_this_chat_preference_for_thread(
        &self,
        thread_id: &str,
        text: &str,
        dismiss_candidate_id: Option<Uuid>,
    ) -> Result<EphemeralChatPreference, ServiceError> {
        let scrubbed = scrub_and_validate_text(text, "session note")?;
        let mut g = self.unlocked_preference_session("saving a preference for this chat")?;
        let key = chat_note_key_for_thread(&g, thread_id)
            .ok_or_else(|| ServiceError::NotFound(thread_id.to_owned()))?;
        let entry = EphemeralChatPreference {
            id: Uuid::new_v4(),
            text: scrubbed,
            created_at: Utc::now().format("%H:%M:%S").to_string(),
        };
        let notes = g.ephemeral_chat_notes.entry(key).or_default();
        if notes.len() >= 64 {
            return Err(ServiceError::ExecutionBlocked(
                "This chat has 64 temporary preferences. Remove one before adding another.".into(),
            ));
        }
        notes.push(entry.clone());
        if let Some(cand_id) = dismiss_candidate_id {
            let mut proposed = g.preferences.clone();
            if proposed.dismiss_item(cand_id).is_ok()
                && g.ledger.save_preferences(&proposed).is_ok()
            {
                g.preferences = proposed;
                g.pending_share_plan = None;
                broadcast_workspace_update(&mut g, None);
            }
        }
        Ok(entry)
    }

    /// Saves a pending long guide/proposal for "Just this chat" in memory and dismisses it on disk.
    pub fn save_just_this_chat_from_guide(
        &self,
        guide_id: &str,
        edited_text: &str,
    ) -> Result<EphemeralChatPreference, ServiceError> {
        let entry = self.save_just_this_chat_preference(edited_text, None)?;
        let _ = self.dismiss_guide(guide_id);
        Ok(entry)
    }

    /// Strictly read-only listing of ephemeral "Just this chat" preferences for the active chat.
    pub fn ephemeral_chat_preferences(&self) -> Vec<EphemeralChatPreference> {
        let g = self.inner.lock().expect("service lock");
        chat_notes_for_thread(&g, &g.workspace_agent.active_thread_id)
    }

    /// Strictly read-only listing of ephemeral "Just this chat" preferences for `thread_id`.
    pub fn ephemeral_chat_preferences_for_thread(
        &self,
        thread_id: &str,
    ) -> Vec<EphemeralChatPreference> {
        let g = self.inner.lock().expect("service lock");
        chat_notes_for_thread(&g, thread_id)
    }

    pub fn remove_ephemeral_chat_preference(&self, id: Uuid) {
        let tid = self
            .inner
            .lock()
            .expect("service lock")
            .workspace_agent
            .active_thread_id
            .clone();
        self.remove_ephemeral_chat_preference_for_thread(&tid, id);
    }

    pub fn remove_ephemeral_chat_preference_for_thread(&self, thread_id: &str, id: Uuid) {
        let mut g = self.inner.lock().expect("service lock");
        if g.meta.locked {
            return;
        }
        let Some(key) = chat_note_key_for_thread(&g, thread_id) else {
            return;
        };
        if let Some(notes) = g.ephemeral_chat_notes.get_mut(&key) {
            notes.retain(|note| note.id != id);
            if notes.is_empty() {
                g.ephemeral_chat_notes.remove(&key);
            }
        }
    }

    pub fn add_manual_preference(
        &self,
        category: AiProfileCategory,
        text: &str,
        scope: PreferenceScope,
    ) -> Result<PreferenceItem, ServiceError> {
        self.commit_preferences(|p| {
            let item =
                PreferenceItem::new_approved(category, text, scope, PreferenceSource::Manual)?;
            p.add_or_update_item(item.clone());
            Ok(item)
        })
    }

    pub fn add_candidate_preference(
        &self,
        category: AiProfileCategory,
        text: &str,
        scope: PreferenceScope,
        conversation_label: &str,
    ) -> Result<PreferenceItem, ServiceError> {
        self.commit_preferences(|p| {
            let item = PreferenceItem::new_candidate(
                category,
                text,
                scope,
                PreferenceSource::SuggestedFromChat {
                    conversation_label: conversation_label.to_owned(),
                },
            )?;
            p.add_or_update_item(item.clone());
            Ok(item)
        })
    }

    pub fn set_preference_enabled(&self, id: Uuid, enabled: bool) -> Result<(), ServiceError> {
        self.commit_preferences(|p| Ok(p.set_item_enabled(id, enabled)?))
    }

    /// Field-scoped mutation for Chat personalization toggle (avoids stale read-modify-write).
    pub fn set_chat_personalization_enabled(&self, enabled: bool) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            p.chat_personalization_enabled = enabled;
            Ok(())
        })
    }

    /// Field-scoped mutation for Local Agent personalization toggle (avoids stale read-modify-write).
    pub fn set_agent_personalization_enabled(&self, enabled: bool) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            p.agent_personalization_enabled = enabled;
            Ok(())
        })
    }

    /// Field-scoped mutation for an AI Profile category toggle.
    pub fn set_preference_category_enabled(
        &self,
        category: AiProfileCategory,
        enabled: bool,
    ) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            if enabled {
                p.enabled_categories.insert(category);
            } else {
                p.enabled_categories.remove(&category);
            }
            Ok(())
        })
    }

    /// Deletes a saved preference item and invalidates any stale share plans.
    pub fn delete_preference_item(&self, id: Uuid) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            let before = p.items.len();
            p.items.retain(|i| i.id != id);
            if p.items.len() == before {
                return Err(PreferencesError::NotFound(id.to_string()).into());
            }
            Ok(())
        })
    }

    /// Field-scoped enable/disable toggle for an optional guide.
    pub fn set_guide_enabled(&self, id: &str, enabled: bool) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            let guide = p
                .guides
                .iter_mut()
                .find(|g| g.id == id)
                .ok_or_else(|| PreferencesError::NotFound(id.to_owned()))?;
            guide.enabled = enabled;
            guide.updated_at = Utc::now();
            if !enabled && p.active_agent_guide_id.as_deref() == Some(id) {
                p.active_agent_guide_id = None;
            }
            Ok(())
        })
    }

    pub fn set_personalization_toggles(
        &self,
        chat_enabled: bool,
        agent_enabled: bool,
    ) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            p.chat_personalization_enabled = chat_enabled;
            p.agent_personalization_enabled = agent_enabled;
            Ok(())
        })
    }

    pub fn set_active_agent_guide(&self, guide_id: Option<String>) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            if let Some(ref gid) = guide_id {
                let valid = p.guides.iter().any(|guide| {
                    guide.id == *gid && guide.status == PreferenceStatus::Approved && guide.enabled
                });
                if !valid {
                    return Err(PreferencesError::NotFound(gid.clone()).into());
                }
            }
            p.active_agent_guide_id = guide_id;
            Ok(())
        })
    }

    pub fn approve_guide(&self, id: &str) -> Result<(), ServiceError> {
        self.commit_preferences(|p| Ok(p.approve_guide(id)?))
    }

    /// Approves a pending guide with optional edited body text (lossless up to `MAX_GUIDE_BODY_BYTES`).
    pub fn approve_guide_with_body(
        &self,
        id: &str,
        edited_body: Option<&str>,
    ) -> Result<PreferenceGuide, ServiceError> {
        self.commit_preferences(|p| approve_guide_body_in_doc(p, id, edited_body))
    }

    /// Atomically approves a pending guide (with optional edited body), enables Local Cloak Agent
    /// personalization, and selects it as the active agent guide in a single persisted write.
    pub fn approve_pending_guide_for_agent(
        &self,
        id: &str,
        edited_body: Option<&str>,
    ) -> Result<PreferenceGuide, ServiceError> {
        self.commit_preferences(|proposed| {
            let saved = approve_guide_body_in_doc(proposed, id, edited_body)?;
            proposed.agent_personalization_enabled = true;
            proposed.active_agent_guide_id = Some(saved.id.clone());
            Ok(saved)
        })
    }

    /// Deletes a local manual guide and clears active selection if needed.
    pub fn delete_guide(&self, id: &str) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            let before = p.guides.len();
            p.guides.retain(|guide| guide.id != id);
            if p.guides.len() == before {
                return Err(PreferencesError::NotFound(id.to_owned()).into());
            }
            if p.active_agent_guide_id.as_deref() == Some(id) {
                p.active_agent_guide_id = None;
            }
            Ok(())
        })
    }

    pub fn dismiss_guide(&self, id: &str) -> Result<(), ServiceError> {
        self.commit_preferences(|p| Ok(p.dismiss_guide(id)?))
    }

    pub fn set_preference_share_target(
        &self,
        id: Uuid,
        app: ShareTargetApp,
        allowed: bool,
    ) -> Result<(), ServiceError> {
        self.commit_rev(|p| {
            let item = p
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
            Ok(())
        })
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
        let tid = self
            .inner
            .lock()
            .expect("service lock")
            .workspace_agent
            .active_thread_id
            .clone();
        self.provenance_breakdown_for_thread(&tid, req)
    }

    /// Thread-scoped plain-English provenance report using the same note-budget rule as Local Ask.
    pub fn provenance_breakdown_for_thread(
        &self,
        thread_id: &str,
        req: &ResolveRequest,
    ) -> Result<PreferenceProvenanceReport, ServiceError> {
        let (doc, notes, isolated) = {
            let g = self.inner.lock().expect("service lock");
            let iso = g
                .workspace_agent
                .thread_by_id(thread_id)
                .is_some_and(|t| t.exclude_personal_context);
            (
                g.preferences.clone(),
                chat_notes_for_thread(&g, thread_id),
                iso,
            )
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

        let mut available = Vec::new();
        let mut excluded = Vec::new();
        let mut estimated_bytes = resolved.estimated_bytes;

        let base_items: Vec<String> = resolved
            .selected_items
            .iter()
            .map(|e| e.text.clone())
            .collect();
        let make_note_row =
            |ep: EphemeralChatPreference, detail: &str, bytes: usize| ProvenanceRow {
                id: format!("chat-only:{}", ep.id),
                label: "Just this chat".into(),
                text_preview: ep.text,
                source_label: format!("Session only · {} (not saved to disk)", ep.created_at),
                reason_detail: detail.into(),
                bytes,
            };
        if req.destination == ResolutionDestination::LocalChat
            && resolved.personalization_active
            && !isolated
        {
            let (fit, omitted) =
                partition_chat_notes_for_budget(&base_items, &notes, req.budget_bytes);
            if !fit.is_empty() {
                let mut combined = base_items.clone();
                for ep in fit {
                    let b = 2 + ep.text.len();
                    combined.push(ep.text.clone());
                    included.push(make_note_row(ep, "Included for this chat session only.", b));
                }
                estimated_bytes = estimated_bytes.max(formatted_chat_prefs_bytes(&combined));
            }
            for ep in omitted {
                excluded.push(make_note_row(
                    ep,
                    "Excluded because it exceeds the local chat preference budget.",
                    0,
                ));
            }
        } else {
            let detail = if req.destination == ResolutionDestination::LocalCloakAgent {
                "Session-only note for Local Chat (not sent to Local Agent)."
            } else if isolated {
                "Excluded for isolated work thread."
            } else {
                "Excluded because Chat personalization is turned off."
            };
            for ep in notes {
                let row = make_note_row(ep, detail, 0);
                if req.destination == ResolutionDestination::LocalCloakAgent {
                    available.push(row);
                } else {
                    excluded.push(row);
                }
            }
        }
        let estimated_tokens = estimated_bytes.div_ceil(4);
        for om in &resolved.omitted_items {
            let text_preview = if om.reason == OmitReason::SecretBlocked {
                "[redacted secret-like item]".to_owned()
            } else {
                lookup_text_for_id(&doc, &om.id).unwrap_or_default()
            };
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
            estimated_bytes,
            budget_bytes: req.budget_bytes,
            estimated_tokens,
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
        let mut g = self.unlocked_preference_session("running the Juniper check")?;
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
        let mut g = self.unlocked_preference_session("applying Juniper changes")?;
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
        let mut proposed = g.preferences.clone();
        proposed.revoke_revision(run.pinned_revision.clone());
        proposed.agent_personalization_enabled = false;
        let new_rev = proposed.revision_counter;
        g.ledger.save_preferences(&proposed)?;
        g.preferences = proposed;
        g.pending_share_plan = None;
        g.workspace_agent.enforce_preference_revocation(new_rev);
        clear_all_chat_notes(&mut g);
        run.patch_invalidated = true;
        run.revoked = true;
        run.notice = Some(JUNIPER_REVOKED_NOTICE.to_owned());
        g.last_juniper_run = Some(run.clone());
        broadcast_workspace_update(&mut g, None);
        Ok(run)
    }

    /// Immediate global preference revocation: invalidates active runs, derived caches,
    /// ephemeral session notes, pending Juniper patches, and staged share plans.
    pub fn revoke_all_active_preferences(
        &self,
        reason: &str,
    ) -> Result<RevocationReport, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let mut revs_to_revoke = BTreeSet::new();
        for req in [
            ResolveRequest::for_local_agent(g.preferences.active_agent_guide_id.clone()),
            ResolveRequest::for_local_chat(),
        ] {
            if let Ok(res) = resolve_preferences(&g.preferences, &req) {
                revs_to_revoke.insert(res.revision);
            }
        }
        let mut proposed = g.preferences.clone();
        let mut invalidated_juniper_run = false;
        let updated_run = g.last_juniper_run.clone().map(|mut run| {
            revs_to_revoke.insert(run.pinned_revision.clone());
            run.patch_invalidated = true;
            run.revoked = true;
            run.notice = Some(JUNIPER_REVOKED_NOTICE.to_owned());
            invalidated_juniper_run = true;
            run
        });
        let revoked_count = revs_to_revoke.len();
        for rev in revs_to_revoke {
            proposed.revoke_revision(rev);
        }
        proposed.chat_personalization_enabled = false;
        proposed.agent_personalization_enabled = false;
        let new_rev = proposed.revision_counter;
        g.ledger.save_preferences(&proposed)?;
        g.preferences = proposed;
        if let Some(run) = updated_run {
            g.last_juniper_run = Some(run);
        }
        let invalidated_share_plan = g.pending_share_plan.take().is_some();
        g.workspace_agent.enforce_preference_revocation(new_rev);
        let cleared_ephemeral_count = clear_all_chat_notes(&mut g);
        broadcast_workspace_update(&mut g, None);
        drop(g);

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
        verify_onefold_dir_has_no_escaping_symlinks(folder)?;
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
                } else if clean.chars().count() > MAX_SHORT_PREFERENCE_CHARS {
                    conflicts.push(OnefoldConflictItem {
                        kind: "long_core_entry".into(),
                        target: frag.layer_label.clone(),
                        detail: format!(
                            "Long entry ({} chars > 500) will be preserved losslessly as a full-length guide instead of truncating.",
                            clean.chars().count()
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
                let has_pi = cand
                    .restricted_runtimes
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case("pi"));
                let pi_suffix = if has_pi {
                    " Standalone Pi targets never grant access to embedded Nanocode."
                } else {
                    ""
                };
                conflicts.push(OnefoldConflictItem {
                    kind: "runtime_scoped".into(),
                    target: cand.id.clone(),
                    detail: format!(
                        "Scoped to external runtime ({}) — excluded unless explicitly selected as a local copy.{pi_suffix}",
                        cand.restricted_runtimes.join(", ")
                    ),
                });
            }
        }
        if preview.excluded_references_count > 0 {
            let ref_label = if preview.excluded_references_count == 1 {
                "1 reference file"
            } else {
                "reference files"
            };
            conflicts.push(OnefoldConflictItem {
                kind: "references_excluded".into(),
                target: "references/".into(),
                detail: if preview.excluded_references_count == 1 {
                    format!("{ref_label} excluded by default for safety.")
                } else {
                    format!(
                        "{} {ref_label} excluded by default for safety.",
                        preview.excluded_references_count
                    )
                },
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
        self.commit_preferences(|proposed| {
            // Separate >500-char core lines so they are preserved losslessly as full-length guides
            // instead of being truncated at 500 chars by `PreferenceItem::new_candidate`.
            let mut short_preview = preview.clone();
            let mut extra_long_guides = 0usize;
            for frag in &mut short_preview.core_fragments {
                if !selected_core_indices.contains(&frag.index) {
                    continue;
                }
                let mut kept_short_lines = Vec::new();
                for raw_line in frag.text.lines() {
                    let clean = raw_line.trim().trim_start_matches(['-', '*', '•']).trim();
                    if clean.is_empty() || clean.starts_with('#') {
                        continue;
                    }
                    if clean.chars().count() > MAX_SHORT_PREFERENCE_CHARS {
                        let body_sha = sha256_prefixed(clean);
                        let already =
                            proposed
                                .guides
                                .iter()
                                .any(|existing| match &existing.source {
                                    GuideSource::OnefoldLocalCopy {
                                        original_path,
                                        original_sha256,
                                        ..
                                    } => {
                                        original_path == &frag.source_path
                                            && original_sha256 == &body_sha
                                    }
                                    _ => false,
                                });
                        if !already && clean.len() <= MAX_GUIDE_BODY_BYTES {
                            let status = if auto_approve {
                                PreferenceStatus::Approved
                            } else {
                                PreferenceStatus::Pending
                            };
                            let mut guide = build_lossless_guide(
                                clean,
                                AiProfileCategory::HowIWork,
                                PreferenceScope::OnThisDeviceCloakAgent,
                                status,
                            );
                            guide.source = GuideSource::OnefoldLocalCopy {
                                original_path: frag.source_path.clone(),
                                layer_label: frag.layer_label.clone(),
                                original_sha256: body_sha,
                                repurposed_from_runtimes: Vec::new(),
                            };
                            proposed.upsert_guide(guide);
                            extra_long_guides += 1;
                        }
                    } else {
                        kept_short_lines.push(raw_line);
                    }
                }
                frag.text = kept_short_lines.join("\n");
            }

            let (items_added, guides_added) = accept_onefold_import(
                proposed,
                &short_preview,
                selected_core_indices,
                selected_guide_ids,
                auto_approve,
            )?;
            Ok((items_added, guides_added + extra_long_guides))
        })
    }

    /// Re-inspects `preview.config_dir` read-only and commits selected items only if the folder's
    /// `input_sha256` still matches `preview.input_sha256`. When the source changed during review,
    /// leaves existing preferences untouched and returns [`OnefoldAcceptOutcome::Stale`].
    pub fn accept_onefold_import_if_unchanged(
        &self,
        preview: &OnefoldImportPreview,
        selected_core_indices: &BTreeSet<usize>,
        selected_guide_ids: &BTreeSet<String>,
        auto_approve: bool,
    ) -> Result<OnefoldAcceptOutcome, ServiceError> {
        if self.inner.lock().expect("service lock").meta.locked {
            return Err(ServiceError::Locked(
                "Unlock Cloak before importing preferences.".into(),
            ));
        }
        let fresh = self.inspect_onefold_folder_root(Path::new(&preview.config_dir))?;
        if fresh.preview.input_sha256 != preview.input_sha256 {
            return Ok(OnefoldAcceptOutcome::Stale {
                refreshed: Box::new(fresh),
            });
        }
        let (items, guides) = self.accept_onefold_import(
            &fresh.preview,
            selected_core_indices,
            selected_guide_ids,
            auto_approve,
        )?;
        Ok(OnefoldAcceptOutcome::Imported { items, guides })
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
        let mut g = self.unlocked_preference_session("sharing preferences")?;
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
        drop(g);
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
        let (home, data_dir) = {
            let g = self.unlocked_preference_session("removing shared preferences")?;
            (
                g.disposable_apps_home.clone(),
                g.cloak_onefold_data_dir.clone(),
            )
        };
        Ok(apply_remove_plan(&home, &data_dir, owner_approved)?)
    }
}

fn sha256_prefixed(text: &str) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(text.as_bytes())))
}

fn scrub_and_validate_text(raw: &str, kind_label: &str) -> Result<String, ServiceError> {
    let scrubbed = PrivacyShield::scrub_secrets(raw)
        .0
        .replace("\r\n", "\n")
        .trim()
        .to_owned();
    if scrubbed.is_empty() {
        return Err(PreferencesError::EmptyText.into());
    }
    if scrubbed.len() > MAX_GUIDE_BODY_BYTES {
        return Err(PreferencesError::InvalidGuide(format!(
            "{kind_label} exceeds maximum size of {MAX_GUIDE_BODY_BYTES} bytes"
        ))
        .into());
    }
    Ok(scrubbed)
}

fn approve_guide_body_in_doc(
    doc: &mut PreferencesDocument,
    id: &str,
    edited_body: Option<&str>,
) -> Result<PreferenceGuide, ServiceError> {
    let guide = doc
        .guides
        .iter_mut()
        .find(|guide| guide.id == id)
        .ok_or_else(|| PreferencesError::NotFound(id.to_owned()))?;
    if let Some(raw) = edited_body {
        let scrubbed = scrub_and_validate_text(raw, "guide")?;
        guide.body_sha256 = sha256_prefixed(&scrubbed);
        if guide.id.starts_with("profile-long-") {
            guide.when = format!(
                "Saved How I Work entry ({} chars, preserved losslessly without truncation)",
                scrubbed.chars().count()
            );
        }
        guide.body = scrubbed;
    }
    guide.status = PreferenceStatus::Approved;
    guide.enabled = true;
    guide.updated_at = Utc::now();
    let out = guide.clone();
    doc.revision_counter = doc.revision_counter.saturating_add(1);
    Ok(out)
}

fn build_lossless_guide(
    body: &str,
    category: AiProfileCategory,
    scope: PreferenceScope,
    status: PreferenceStatus,
) -> PreferenceGuide {
    let body_sha256 = sha256_prefixed(body);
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
        id: format!("profile-long-{}", Uuid::new_v4().simple()),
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
