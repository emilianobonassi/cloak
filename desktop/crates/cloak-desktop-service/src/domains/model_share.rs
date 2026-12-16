//! Confined Swarm / Model Share service wrapper (`cloak_model_share::runtime::ShareRuntimeManager`).
//!
//! Enforces four strict boundaries:
//! 1. Ordinary curated downloads (`cloak_core::models`) stay completely separate from Swarm transfers.
//! 2. Transfer transport defaults to `DownloadTransportMode::HttpsOnly`; confined P2P requires
//!    explicit user consent plus an enforced OS sandbox (`Seatbelt` / `AppContainer` /
//!    `Landlock+seccomp`) and never falls back to unconfined transport.
//! 3. Optional seeding is strictly OFF by default, gated by stored `RedistributionRightsDecision`
//!    and `seed_blocks`, and unconditionally torn down via `sync_policy` + `stop_transfers`
//!    whenever security posture tightens to `LocalOnly`, `AnonCloud`, or `OfflineSession`.
//! 4. Adopted Swarm bundles (`adopt_install_for_local_chat`) register their verified runtime path
//!    and exact `model_id` / filename into `DesktopService`'s local picker model registry and
//!    trigger `workspace_refresh_local_models_async()` so `Local -> Models` and Chat see them
//!    immediately with zero disk scan during UI `render()`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use cloak_core::local_models_studio::{ArtifactProvenance, PinnedArtifactStore};
use cloak_core::models::detect_system_memory_gib;
use cloak_core::security_profile::SecurityProfile;

pub use cloak_model_share::contracts::RedistributionRightsDecision;
pub use cloak_model_share::coordinator::{
    ActiveShareRecord, CommittedInstallRecord, SharingState, TransferJobPhase,
};
pub use cloak_model_share::openface::{
    ControlPlaneContext, DEFAULT_OPENFACE_MIRROR, OpenFaceAuditedItem, OpenFaceBrowseQuery,
    OpenFaceBrowseResponse, OpenFaceBrowseRow, OpenFaceDownloadFile, OpenFaceError,
    OpenFaceSelection,
};
pub use cloak_model_share::pirateface::{
    DEFAULT_PIRATEFACE_API, PirateFaceHomeResponse, PirateFaceMakerModel, PirateFaceRepoLookup,
    PirateFaceSpotlight, fetch_pirateface_home, lookup_pirateface_repo,
};
pub use cloak_model_share::runtime::{
    AdoptInstallForChatResult, DownloadTransportMode, LiveTransferStatus, OpenFaceDownloadRequest,
    PirateFaceDownloadRequest, PolicySyncOutcome, SeedingPolicyConfig, SeedingPolicyPreset,
    ShareRuntimeManager, ShareRuntimeSnapshot, adopt_install_for_local_chat,
    available_volume_bytes, load_seeding_policy, save_seeding_policy,
};
pub use cloak_model_share::sandbox::{WorkerSandboxPosture, probe_worker_sandbox_posture};
pub use cloak_model_share::snapshot::{
    SnapshotSyncResult, search_local_snapshot, snapshot_local_status, sync_openface_snapshot,
};
pub use cloak_model_share::storage_interop::{
    CowTransferMode, CrossSeedIngestResult, CrossSeedMatchedFile, CrossSeedRepoMatch,
    CrossSeedScanResult, DiscoveredModelRoot, HfCacheExportResult, OllamaExportResult,
    WeightDedupeReport, discover_default_model_dirs, export_install_to_hf_cache,
    export_install_to_ollama, scan_and_dedupe_local_weights, scan_local_dirs_for_cross_seed,
};

use crate::domains::workspace_agent::runtime::{imported_model_labels, inspect_imported_model};
use crate::domains::workspace_agent::{WorkspaceAgentSnapshot, sha256_hex};
use crate::service::{DesktopService, ServiceInner, wire_to_profile};

type ServiceShareRegistry = Vec<(Weak<Mutex<ServiceInner>>, Arc<ShareRuntimeManager>)>;

static SERVICE_SHARE_MANAGERS: OnceLock<Mutex<ServiceShareRegistry>> = OnceLock::new();

fn share_manager_for_service(svc: &DesktopService) -> Arc<ShareRuntimeManager> {
    let target = Arc::downgrade(&svc.inner);
    let registry = SERVICE_SHARE_MANAGERS.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = registry.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|(weak, _)| weak.strong_count() > 0);
    if let Some((_, mgr)) = guard.iter().find(|(weak, _)| Weak::ptr_eq(weak, &target)) {
        return Arc::clone(mgr);
    }
    let mgr = Arc::new(ShareRuntimeManager::default());
    guard.push((target, Arc::clone(&mgr)));
    mgr
}

/// Returns true only when external direct model transfers (HTTPS / confined P2P / seeding)
/// are permitted under the active security profile and offline session posture.
pub fn direct_model_transfers_allowed(
    profile: SecurityProfile,
    offline_session_enforced: bool,
) -> bool {
    !offline_session_enforced && profile == SecurityProfile::PrivateCloud
}

/// Plain-English explanation when direct Swarm transfers or seeding are blocked by policy.
pub fn blocked_swarm_transfer_reason(
    profile: SecurityProfile,
    offline_session_enforced: bool,
) -> String {
    if offline_session_enforced {
        return concat!(
            "Offline Session is enforced. All Swarm downloads, catalog syncs, ",
            "and P2P seeding are blocked."
        )
        .into();
    }
    match profile {
        SecurityProfile::LocalOnly => concat!(
            "Local only blocks all external Swarm transfers and seeding. ",
            "Switch to Private cloud to fetch verified bundles."
        )
        .into(),
        SecurityProfile::AnonCloud => concat!(
            "Anonymous cloud pauses direct HTTPS and P2P Swarm transfers so your IP ",
            "is not exposed. Switch to Private cloud to transfer bundles."
        )
        .into(),
        SecurityProfile::PrivateCloud => String::new(),
    }
}

/// Returns true when a `LiveTransferStatus::phase` represents an in-flight transfer or seed.
pub fn is_active_transfer_phase(phase: &str) -> bool {
    matches!(
        phase,
        "checking" | "starting" | "downloading" | "verifying" | "seeding" | "stopping"
    )
}

/// Human-readable short badge for the detected OS confinement posture.
pub fn sandbox_posture_short_label(posture: &WorkerSandboxPosture) -> &'static str {
    if !posture.sandbox_enforced {
        return "P2P Disabled (No OS Sandbox)";
    }
    match posture.sandbox_mode.as_str() {
        "macos-seatbelt" => "Seatbelt",
        "windows-appcontainer" => "AppContainer",
        "linux-landlock-seccomp" => "Landlock+seccomp",
        _ => "Confined Worker",
    }
}

/// Enforces Boundary #2: `HttpsOnly` never silently enables P2P, and `P2pConfined` requires
/// both explicit user IP-disclosure consent and an enforced OS confinement sandbox.
pub fn validate_transport_boundary(
    transport: DownloadTransportMode,
    explicit_p2p_consent: bool,
    posture: &WorkerSandboxPosture,
) -> Result<(), String> {
    match transport {
        DownloadTransportMode::HttpsOnly => Ok(()),
        DownloadTransportMode::P2pConfined => {
            if !explicit_p2p_consent {
                return Err(concat!(
                    "Explicit user consent is required before starting a confined P2P ",
                    "download (exposes your IP address to peers)."
                )
                .into());
            }
            if !posture.p2p_allowed() {
                return Err(format!(
                    "Confined P2P requires an active OS sandbox: {}",
                    posture.detail
                ));
            }
            Ok(())
        }
        DownloadTransportMode::AutoHybrid => {
            if !explicit_p2p_consent {
                return Err(concat!(
                    "Explicit user consent is required before enabling hybrid P2P ",
                    "downloads (exposes your IP address to peers)."
                )
                .into());
            }
            Ok(())
        }
    }
}

/// Input parameters for starting a real OpenFace verified download.
#[derive(Debug, Clone)]
pub struct SwarmOpenFaceStartInput {
    pub selection: OpenFaceSelection,
    pub include_patterns: Vec<String>,
    pub transport_mode: DownloadTransportMode,
    pub allow_dht: bool,
    pub explicit_p2p_consent: bool,
}

/// Input parameters for starting a real Pirate Face verified download.
#[derive(Debug, Clone)]
pub struct SwarmPirateFaceStartInput {
    pub api_base: Option<String>,
    pub repo_id: String,
    pub quant: Option<String>,
    pub include_patterns: Vec<String>,
    pub license_hint: Option<String>,
    pub expected_revision: Option<String>,
    pub expected_infohash: Option<String>,
    pub expected_manifest_fingerprint: Option<String>,
    pub transport_mode: DownloadTransportMode,
    pub allow_dht: bool,
    pub explicit_p2p_consent: bool,
}

/// Input parameters for starting an explicitly authorized read-only confined seeding session.
#[derive(Debug, Clone)]
pub struct SwarmSeedStartInput {
    pub install_id: String,
    pub upload_cap_bps: Option<u64>,
    pub allow_dht: bool,
    pub explicit_seed_consent: bool,
}

/// Verified Swarm bundle adopted into Cloak's local Chat / Models inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdoptedSwarmModel {
    pub install_id: String,
    pub artifact_id: String,
    pub model_id: String,
    pub filename: String,
    pub display_name: String,
    pub picker_display_name: String,
    pub format: String,
    pub runtime_path: String,
    pub total_bytes: u64,
    pub activated: bool,
}

/// Thin real service wrapper around `ShareRuntimeManager` bound to one Cloak `data_dir`.
#[derive(Clone)]
pub struct ModelShareService {
    data_dir: PathBuf,
    manager: Arc<ShareRuntimeManager>,
}

impl ModelShareService {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            manager: Arc::new(ShareRuntimeManager::default()),
        }
    }

    pub fn with_manager(data_dir: PathBuf, manager: Arc<ShareRuntimeManager>) -> Self {
        Self { data_dir, manager }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn manager(&self) -> &Arc<ShareRuntimeManager> {
        &self.manager
    }

    pub fn probe_worker_sandbox_posture() -> WorkerSandboxPosture {
        probe_worker_sandbox_posture()
    }

    pub fn snapshot(&self) -> Result<ShareRuntimeSnapshot, String> {
        self.manager.snapshot(&self.data_dir)
    }

    pub fn local_snapshot_status(&self) -> Option<SnapshotSyncResult> {
        snapshot_local_status(&self.data_dir)
    }

    pub fn search_offline_catalog(
        &self,
        query: &OpenFaceBrowseQuery,
    ) -> Result<OpenFaceBrowseResponse, OpenFaceError> {
        search_local_snapshot(&self.data_dir, query)
    }

    pub async fn sync_offline_snapshot(
        &self,
        mirror_url: Option<&str>,
        force_refresh: bool,
        offline_only: bool,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) -> Result<SnapshotSyncResult, OpenFaceError> {
        if !offline_only && !direct_model_transfers_allowed(profile, offline_session_enforced) {
            return Err(OpenFaceError::PolicyDenied(blocked_swarm_transfer_reason(
                profile,
                offline_session_enforced,
            )));
        }
        sync_openface_snapshot(
            &self.data_dir,
            mirror_url,
            force_refresh,
            offline_only,
            ControlPlaneContext {
                tor_socks_proxy: None,
                via_tor: false,
                profile,
                offline_session_enforced,
            },
        )
        .await
    }

    pub async fn fetch_pirateface_home(
        &self,
        api_base: Option<&str>,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) -> Result<PirateFaceHomeResponse, OpenFaceError> {
        if !direct_model_transfers_allowed(profile, offline_session_enforced) {
            return Err(OpenFaceError::PolicyDenied(blocked_swarm_transfer_reason(
                profile,
                offline_session_enforced,
            )));
        }
        fetch_pirateface_home(
            Some(&self.data_dir),
            api_base,
            ControlPlaneContext {
                tor_socks_proxy: None,
                via_tor: false,
                profile,
                offline_session_enforced,
            },
        )
        .await
    }

    pub async fn lookup_pirateface_repo(
        &self,
        api_base: Option<&str>,
        repo_id: &str,
        quant: Option<&str>,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) -> Result<PirateFaceRepoLookup, OpenFaceError> {
        if !direct_model_transfers_allowed(profile, offline_session_enforced) {
            return Err(OpenFaceError::PolicyDenied(blocked_swarm_transfer_reason(
                profile,
                offline_session_enforced,
            )));
        }
        lookup_pirateface_repo(
            Some(&self.data_dir),
            api_base,
            repo_id,
            quant,
            ControlPlaneContext {
                tor_socks_proxy: None,
                via_tor: false,
                profile,
                offline_session_enforced,
            },
        )
        .await
    }

    pub async fn start_openface_download(
        &self,
        input: SwarmOpenFaceStartInput,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) -> Result<LiveTransferStatus, OpenFaceError> {
        if !direct_model_transfers_allowed(profile, offline_session_enforced) {
            return Err(OpenFaceError::PolicyDenied(blocked_swarm_transfer_reason(
                profile,
                offline_session_enforced,
            )));
        }
        let posture = probe_worker_sandbox_posture();
        validate_transport_boundary(input.transport_mode, input.explicit_p2p_consent, &posture)
            .map_err(OpenFaceError::PolicyDenied)?;
        let use_p2p = matches!(
            input.transport_mode,
            DownloadTransportMode::P2pConfined | DownloadTransportMode::AutoHybrid
        );
        self.manager
            .start_openface_download_with_options(OpenFaceDownloadRequest {
                data_dir: self.data_dir.clone(),
                selection: input.selection,
                include_patterns: input.include_patterns,
                use_p2p,
                transport_mode: Some(input.transport_mode),
                allow_dht: input.allow_dht,
                tor_socks_proxy: None,
                via_tor: false,
                profile,
                offline_session_enforced,
                explicit_p2p_consent: input.explicit_p2p_consent,
            })
            .await
    }

    pub async fn start_pirateface_download(
        &self,
        input: SwarmPirateFaceStartInput,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) -> Result<LiveTransferStatus, OpenFaceError> {
        if !direct_model_transfers_allowed(profile, offline_session_enforced) {
            return Err(OpenFaceError::PolicyDenied(blocked_swarm_transfer_reason(
                profile,
                offline_session_enforced,
            )));
        }
        let posture = probe_worker_sandbox_posture();
        validate_transport_boundary(input.transport_mode, input.explicit_p2p_consent, &posture)
            .map_err(OpenFaceError::PolicyDenied)?;
        let use_p2p = matches!(
            input.transport_mode,
            DownloadTransportMode::P2pConfined | DownloadTransportMode::AutoHybrid
        );
        self.manager
            .start_pirateface_download(PirateFaceDownloadRequest {
                data_dir: self.data_dir.clone(),
                api_base: input.api_base,
                repo_id: input.repo_id,
                quant: input.quant,
                include_patterns: input.include_patterns,
                license_hint: input.license_hint,
                expected_revision: input.expected_revision,
                expected_infohash: input.expected_infohash,
                expected_manifest_fingerprint: input.expected_manifest_fingerprint,
                use_p2p,
                transport_mode: Some(input.transport_mode),
                allow_dht: input.allow_dht,
                tor_socks_proxy: None,
                via_tor: false,
                profile,
                offline_session_enforced,
                explicit_p2p_consent: input.explicit_p2p_consent,
            })
            .await
    }

    /// Starts optional read-only confined seeding strictly gated by explicit consent,
    /// active OS sandbox, live policy, and stored `RedistributionRightsDecision` / `seed_blocks`.
    pub async fn start_seed_for_install(
        &self,
        input: SwarmSeedStartInput,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) -> Result<LiveTransferStatus, String> {
        if !direct_model_transfers_allowed(profile, offline_session_enforced) {
            return Err(blocked_swarm_transfer_reason(
                profile,
                offline_session_enforced,
            ));
        }
        if !input.explicit_seed_consent {
            return Err(concat!(
                "Seeding is off by default. Enable seeding explicitly before sharing ",
                "verified model weights."
            )
            .into());
        }
        let posture = probe_worker_sandbox_posture();
        if !posture.p2p_allowed() {
            return Err(format!(
                "Confined seeding requires an active OS sandbox: {}",
                posture.detail
            ));
        }
        let snap = self.snapshot()?;
        if !snap.coordinator.installs.contains_key(&input.install_id) {
            return Err(format!(
                "Committed bundle '{}' was not found on this device.",
                input.install_id
            ));
        }
        if let Some(reason) = snap.seed_blocks.get(&input.install_id) {
            return Err(format!(
                "Seeding blocked for '{}': {reason}",
                input.install_id
            ));
        }
        self.manager
            .start_seed_for_install(
                self.data_dir.clone(),
                input.install_id,
                input.upload_cap_bps,
                input.allow_dht,
                profile,
                offline_session_enforced,
                input.explicit_seed_consent,
            )
            .await
    }

    pub async fn stop_transfers(&self, target_id: Option<&str>) -> Result<usize, String> {
        self.manager.stop_transfers(&self.data_dir, target_id).await
    }

    /// Unconditionally syncs policy to `ShareRuntimeManager` and stops every live transfer/seed
    /// whenever posture tightens to `LocalOnly`, `AnonCloud`, or `OfflineSession`.
    pub async fn enforce_policy_teardown(
        &self,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) -> Result<PolicySyncOutcome, String> {
        let mut outcome = self
            .manager
            .sync_policy(&self.data_dir, profile, offline_session_enforced)
            .await?;
        if !direct_model_transfers_allowed(profile, offline_session_enforced) {
            let extra = self.manager.stop_transfers(&self.data_dir, None).await?;
            outcome.stopped_live = outcome.stopped_live.saturating_add(extra);
        }
        Ok(outcome)
    }

    pub fn adopt_install_for_local_chat(
        &self,
        install_id: &str,
        set_active: bool,
    ) -> Result<AdoptInstallForChatResult, String> {
        let host_ram_bytes = detect_system_memory_gib()
            .unwrap_or(16)
            .saturating_mul(1024 * 1024 * 1024);
        let free_disk = available_volume_bytes(&self.data_dir);
        adopt_install_for_local_chat(
            &self.data_dir,
            install_id,
            host_ram_bytes,
            free_disk,
            set_active,
        )
    }

    pub fn dedupe_local_weights(
        &self,
        dirs: &[PathBuf],
        apply_cow: bool,
    ) -> Result<WeightDedupeReport, OpenFaceError> {
        scan_and_dedupe_local_weights(&self.data_dir, dirs, apply_cow)
    }

    pub fn discover_model_cache_dirs(&self) -> Vec<DiscoveredModelRoot> {
        discover_default_model_dirs()
    }

    pub fn scan_cross_seed_dirs(
        &self,
        dirs: &[PathBuf],
    ) -> Result<CrossSeedScanResult, OpenFaceError> {
        scan_local_dirs_for_cross_seed(&self.data_dir, dirs, None)
    }

    pub fn ingest_cross_seed_repo(
        &self,
        infohash_v2: &str,
        matched_files: &[CrossSeedMatchedFile],
    ) -> Result<CrossSeedIngestResult, OpenFaceError> {
        self.manager
            .ingest_cross_seed_repo(&self.data_dir, infohash_v2, matched_files)
    }

    pub fn export_install_to_hf_cache(
        &self,
        install_id: &str,
        hub_dir_override: Option<&Path>,
        preserve_existing_ref: bool,
    ) -> Result<HfCacheExportResult, OpenFaceError> {
        export_install_to_hf_cache(
            &self.data_dir,
            install_id,
            hub_dir_override,
            preserve_existing_ref,
        )
    }

    pub fn export_install_to_ollama(
        &self,
        install_id: &str,
        model_name_override: Option<&str>,
        invoke_cli: bool,
    ) -> Result<OllamaExportResult, OpenFaceError> {
        export_install_to_ollama(&self.data_dir, install_id, model_name_override, invoke_cli)
    }

    pub fn load_seeding_policy(&self) -> SeedingPolicyConfig {
        load_seeding_policy(&self.data_dir)
    }

    pub fn save_seeding_policy(
        &self,
        cfg: SeedingPolicyConfig,
    ) -> Result<SeedingPolicyConfig, String> {
        save_seeding_policy(&self.data_dir, cfg)
    }

    pub fn pack_local_dir_for_sharing(
        &self,
        source_dir: &Path,
        repo_id: &str,
        revision_sha: &str,
        license_spdx: &str,
    ) -> Result<CommittedInstallRecord, String> {
        self.manager.pack_local_dir_for_sharing(
            &self.data_dir,
            source_dir,
            repo_id,
            revision_sha,
            license_spdx,
        )
    }

    pub fn telemetry_flags(&self) -> (bool, bool, bool) {
        self.manager.telemetry_flags()
    }
}

fn register_verified_path_in_workspace(
    svc: &DesktopService,
    runtime_path: &Path,
) -> Result<(String, String, String, u64), String> {
    let insp = inspect_imported_model(runtime_path);
    if !insp.installed {
        return Err(format!(
            "Adopted runtime path '{}' is not a runnable GGUF file or MLX directory.",
            runtime_path.display()
        ));
    }
    let canon = fs::canonicalize(runtime_path).unwrap_or_else(|_| runtime_path.to_path_buf());
    let filename = canon
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "swarm-model.gguf".into());
    let mut g = svc.inner.lock().expect("service lock");
    let existing_key = g
        .workspace_agent
        .imported_local_models
        .iter()
        .find(|(_, p)| *p == &canon)
        .map(|(k, _)| k.clone());
    let model_id = if let Some(key) = existing_key {
        key
    } else {
        let base_key = format!("imported:{filename}");
        let key = match g.workspace_agent.imported_local_models.get(&base_key) {
            Some(other) if other != &canon => {
                let tag = &sha256_hex(canon.to_string_lossy().as_bytes())[..8];
                format!("imported:{filename}#{tag}")
            }
            _ => base_key,
        };
        g.workspace_agent
            .imported_local_models
            .insert(key.clone(), canon.clone());
        g.workspace_agent.missing_local_model_override = None;
        g.workspace_agent.local_models_refresh_gen =
            g.workspace_agent.local_models_refresh_gen.saturating_add(1);
        key
    };
    let (manifest_name, picker_display_name) = imported_model_labels(&model_id, &canon);
    Ok((
        model_id,
        manifest_name,
        picker_display_name,
        insp.total_bytes,
    ))
}

impl DesktopService {
    /// Returns this service instance's isolated `ModelShareService` bound to `self.data_dir()`.
    pub fn model_share_service(&self) -> ModelShareService {
        ModelShareService::with_manager(self.data_dir(), share_manager_for_service(self))
    }

    /// Reads the live `(SecurityProfile, offline_session_enforced)` posture for Swarm gating.
    pub fn model_share_live_policy(&self) -> (SecurityProfile, bool) {
        let g = self.inner.lock().expect("service lock");
        (
            wire_to_profile(&g.meta.security_profile),
            g.meta.offline_session_enforced,
        )
    }

    pub fn model_share_sandbox_posture(&self) -> WorkerSandboxPosture {
        ModelShareService::probe_worker_sandbox_posture()
    }

    pub fn model_share_snapshot(&self) -> Result<ShareRuntimeSnapshot, String> {
        self.model_share_service().snapshot()
    }

    pub fn model_share_search_offline_catalog(
        &self,
        query: &OpenFaceBrowseQuery,
    ) -> Result<OpenFaceBrowseResponse, OpenFaceError> {
        self.model_share_service().search_offline_catalog(query)
    }

    /// Triggers an immediate off-thread policy teardown (`sync_policy` + `stop_transfers`)
    /// on the shared Tokio runtime whenever security posture tightens.
    pub fn model_share_enforce_policy_teardown_async(
        &self,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) {
        let share = self.model_share_service();
        drop(self.runtime_bridge().spawn(async move {
            let _ = share
                .enforce_policy_teardown(profile, offline_session_enforced)
                .await;
        }));
    }

    /// Adopts a committed, SHA-256-verified Swarm bundle into Cloak's local models inventory,
    /// registers its verified runtime path for Chat's off-lock picker cache, and immediately
    /// refreshes Wave 2A's off-lock `Arc<[LocalPickerModel]>` cache on the caller's thread.
    pub fn model_share_adopt_install_for_chat(
        &self,
        install_id: &str,
        set_active: bool,
    ) -> Result<AdoptedSwarmModel, String> {
        let adopted = self
            .model_share_service()
            .adopt_install_for_local_chat(install_id, set_active)?;
        let runtime_path = PathBuf::from(&adopted.runtime_path);
        let (model_id, filename, picker_display_name, total_bytes) =
            register_verified_path_in_workspace(self, &runtime_path)?;
        let _ = self.workspace_refresh_local_models();
        Ok(AdoptedSwarmModel {
            install_id: adopted.install_id,
            artifact_id: adopted.artifact.artifact_id,
            model_id,
            filename,
            display_name: adopted.artifact.display_name,
            picker_display_name,
            format: adopted.format,
            runtime_path: adopted.runtime_path,
            total_bytes,
            activated: adopted.activated,
        })
    }

    /// Selects an adopted Swarm model on the Local Chat route while honoring First-Turn Route Lock.
    pub fn model_share_use_adopted_in_chat(
        &self,
        adopted: &AdoptedSwarmModel,
    ) -> WorkspaceAgentSnapshot {
        self.workspace_request_route_change_with_id(
            "local",
            Some(&adopted.model_id),
            &adopted.picker_display_name,
            false,
        )
    }

    /// Re-hydrates previously adopted Swarm bundles from `PinnedArtifactStore` into Chat's
    /// local picker cache strictly off-lock (never called during UI `render()`).
    pub fn model_share_sync_pinned_adopted_models(&self) -> usize {
        let data_dir = self.data_dir();
        let views_root = data_dir.join("model-share/runtime-views");
        let Ok(canon_views_root) = fs::canonicalize(&views_root) else {
            return 0;
        };
        let store = PinnedArtifactStore::open(&data_dir);
        let mut added = 0usize;
        for art in &store.data.artifacts {
            if !art.files_verified {
                continue;
            }
            let candidate = match &art.provenance {
                ArtifactProvenance::LocalFile { path } => Some(PathBuf::from(path)),
                ArtifactProvenance::HuggingFace { .. } => art.local_dir.as_ref().map(PathBuf::from),
            };
            let Some(path) = candidate else {
                continue;
            };
            let Ok(canon) = fs::canonicalize(&path) else {
                continue;
            };
            if !canon.starts_with(&canon_views_root) {
                continue;
            }
            let already = {
                let g = self.inner.lock().expect("service lock");
                g.workspace_agent
                    .imported_local_models
                    .values()
                    .any(|p| p == &canon)
            };
            if !already && register_verified_path_in_workspace(self, &canon).is_ok() {
                added += 1;
            }
        }
        if added > 0 {
            let _ = self.workspace_refresh_local_models();
        }
        added
    }
}
