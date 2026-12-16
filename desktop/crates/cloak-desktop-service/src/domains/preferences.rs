//! Host-owned AI Profile & Onefold Portable Preferences domain methods on `DesktopService`.

use chrono::Utc;
use cloak_core::ai_profile::AiProfileCategory;
use cloak_preferences::{
    OnefoldImportPreview, PreferenceItem, PreferenceScope, PreferenceSource, PreferencesDocument,
    PreferencesError, PreferencesPreview, RemovePlanPreview, RemoveResult, ResolveRequest,
    ResolvedPreferences, ShareApplyResult, ShareCheckReport, SharePlanPreview, ShareTargetApp,
    accept_onefold_import, apply_remove_plan, apply_share_plan, check_shared_targets,
    inspect_onefold_folder_readonly, plan_remove_targets, plan_share_to_apps, preview_preferences,
    resolve_preferences,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::domains::types::ServiceError;
use crate::preferences::{
    JUNIPER_REVOKED_NOTICE, JuniperAgentRun, JuniperProjectFixture, apply_juniper_run_patch,
    execute_juniper_pottery_check,
};
use crate::service::DesktopService;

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
        g.ledger.save_preferences(&g.preferences)?;
        Ok(item)
    }

    pub fn dismiss_candidate_preference(&self, id: Uuid) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.dismiss_item(id)?;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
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
        g.ledger.save_preferences(&g.preferences)?;
        Ok(item)
    }

    pub fn set_preference_enabled(&self, id: Uuid, enabled: bool) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.set_item_enabled(id, enabled)?;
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
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn dismiss_guide(&self, id: &str) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.dismiss_guide(id)?;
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
        let new_rev = g.preferences.revision_counter;
        g.workspace_agent.enforce_preference_revocation(new_rev);
        g.ledger.save_preferences(&g.preferences)?;
        run.patch_invalidated = true;
        run.revoked = true;
        run.notice = Some(JUNIPER_REVOKED_NOTICE.to_owned());
        g.last_juniper_run = Some(run.clone());
        Ok(run)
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
