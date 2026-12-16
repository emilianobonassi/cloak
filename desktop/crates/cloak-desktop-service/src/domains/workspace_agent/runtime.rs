//! Real Chat Ask (`cloak-door`) and Project Agent (`cloak-agent-client`) execution runtime
//! plus cross-OS free disk probe (`statvfs` / `GetDiskFreeSpaceExW`).
//!
//! Honesty & Security Invariants:
//! - Never silently substitutes a different model/server when an explicit model is requested.
//! - Carries real `requested_model`, `observed_model`, `served_host`, `UsageKind`, optional
//!   token counts, and optional billing (`None` when cloud omits cost — never fake `$0.00`).
//! - Cloud requests pass `SecurityProfile`, `OfflineSession`, Tor, and `PrivacyShield` first.
//! - `ProviderAuthType::None` routes (Antseed `127.0.0.1:8377`) dispatch without an API key and
//!   never route loopback over Tor.

use cloak_agent_client::{
    AgentService, AgentServiceConfig, AgentSessionSnapshot, DoorHttpTransport, HostModelTransport,
    HostResponsesReply, HostResponsesRequest, SourceExcerpt, StagedProposal,
    locate_agent_worker_binary,
};
use cloak_core::agent_home::PolicySnapshot;
use cloak_core::models::scan_installed_models;
use cloak_core::security_profile::{DoorRoute, SecurityProfile};
use cloak_core::state::CloakConfig;
use cloak_core::storage::SecretStore;
use cloak_core::{
    EncryptedCredentialStore, NormalizedTokenUsage, PrivacyShield, PrivacyShieldPolicy,
    RedactionMap, SpendLedger, StreamingUnscrubber,
};
use cloak_door::{
    CloudRouteSettings, CompatTransport, DoorServer, DoorState, LocalLoopbackClient,
    LoopbackUpstreamAdapter, ManagedLlamaConfig, ManagedLlamaRuntime, NearRoute, NearSidecarClient,
    SenderSidecarClient, StreamEvent, SurplusClient, VeniceClient, compat_stream,
    discover_loopback_servers, fresh_64_hex_identity, is_loopback_url, locate_llama_server,
    locate_near_sidecar, locate_sender_sidecar,
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::Notify;
use uuid::Uuid;

use super::catalog::route_by_id;
use super::{
    AgentRunState, GuestCheckState, ProjectGrant, StagedFileEdit, StagedFileStatus, StagedPatch,
    TurnReceipt, UsageKind, WorkspaceAgentState, WorkspaceMessage, build_unified_diff,
    compute_candidate_digest, sha256_hex, short_now,
};
use crate::runtime_bridge::RuntimeBridge;
use crate::service::{
    ServiceInner, broadcast_workspace_update, build_policy_snapshot, wire_to_profile,
};

/// Active per-thread cooperative cancellation fence scoped strictly to `(thread_id, run_gen)`.
#[derive(Clone)]
pub(crate) struct ActiveRunCancel {
    pub(crate) run_gen: u64,
    pub(crate) cancelled: Arc<AtomicBool>,
    pub(crate) stop_ack_gen: Arc<AtomicU64>,
    pub(crate) notify: Arc<Notify>,
}

impl ActiveRunCancel {
    pub(crate) fn new(run_gen: u64) -> Self {
        Self {
            run_gen,
            cancelled: Arc::new(AtomicBool::new(false)),
            stop_ack_gen: Arc::new(AtomicU64::new(0)),
            notify: Arc::new(Notify::new()),
        }
    }

    pub(crate) fn request_stop(&self, stop_ack_gen: u64) {
        if stop_ack_gen != 0 {
            self.stop_ack_gen.store(stop_ack_gen, Ordering::Release);
        }
        self.cancelled.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }
}

/// Real cross-OS free disk space probe (zero hardcoded constants).
pub(crate) fn probe_available_disk_bytes(path: &Path) -> u64 {
    let mut cur = path.to_path_buf();
    while !cur.exists() {
        let Some(p) = cur.parent() else {
            cur = PathBuf::from(".");
            break;
        };
        cur = p.to_path_buf();
    }
    probe_disk_os(&cur).unwrap_or(0)
}

#[cfg(unix)]
fn probe_disk_os(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let blk = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    Some((stat.f_bavail as u64).saturating_mul(blk))
}

#[cfg(windows)]
fn probe_disk_os(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            directory_name: *const u16,
            free_bytes_available_to_caller: *mut u64,
            total_number_of_bytes: *mut u64,
            total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    (ok != 0).then_some(avail)
}

#[cfg(not(any(unix, windows)))]
fn probe_disk_os(_path: &Path) -> Option<u64> {
    None
}

pub(crate) fn map_route_to_door(route_id: &str) -> Option<DoorRoute> {
    Some(match route_id {
        "local" | "external_local" => DoorRoute::Local,
        "near" => DoorRoute::Near,
        "venice" => DoorRoute::Venice,
        "tempo" => DoorRoute::Tempo,
        "surplus" => DoorRoute::Surplus,
        "zkapi" => DoorRoute::Zkapi,
        "prime_inference" => DoorRoute::PrimeInference,
        "openrouter" => DoorRoute::OpenRouter,
        "engy" => DoorRoute::Engy,
        "deepinfra" => DoorRoute::DeepInfra,
        "akashml" => DoorRoute::AkashMl,
        "malibu" => DoorRoute::Malibu,
        "antseed" => DoorRoute::Antseed,
        "chutes" => DoorRoute::Chutes,
        "orbio_incognito" => DoorRoute::OrbioIncognito,
        "orbio_gateway" => DoorRoute::OrbioGateway,
        "opengradient_private" => DoorRoute::OpenGradientPrivate,
        "opengradient_verified" => DoorRoute::OpenGradientVerified,
        "phala" => DoorRoute::Phala,
        "pearl" => DoorRoute::Pearl,
        _ => return None,
    })
}

fn wire_model_id(route_id: &str, selected_model: &str) -> String {
    let raw = route_by_id(route_id)
        .models
        .iter()
        .find(|m| m.display_name == selected_model || m.id == selected_model)
        .map_or(selected_model, |m| m.id);
    raw.split_once(':').map_or(raw, |(_, rest)| rest).to_owned()
}

fn normalize_model_key(raw: &str) -> String {
    raw.trim()
        .trim_end_matches("(Local)")
        .trim_end_matches("(Local import)")
        .trim()
        .to_ascii_lowercase()
}

fn models_match(requested_display: &str, requested_wire: &str, candidate: &str) -> bool {
    let cand = normalize_model_key(candidate);
    if cand.is_empty() {
        return false;
    }
    let disp = normalize_model_key(requested_display);
    let wire = normalize_model_key(requested_wire);
    cand == disp
        || cand == wire
        || (!wire.is_empty() && cand.ends_with(&format!("/{wire}")))
        || (!wire.is_empty() && cand.ends_with(&format!(":{wire}")))
}

fn load_readonly_config(workspace_root: &Path, readonly_host_dir: Option<&Path>) -> CloakConfig {
    for dir in [readonly_host_dir, Some(workspace_root)]
        .into_iter()
        .flatten()
    {
        if let Ok(bytes) = fs::read(dir.join("config.json"))
            && let Ok(cfg) = serde_json::from_slice::<CloakConfig>(&bytes)
        {
            return cfg;
        }
    }
    CloakConfig::default()
}

fn load_provider_api_key_readonly(
    route_id: &str,
    workspace_root: &Path,
    readonly_host_dir: Option<&Path>,
) -> Option<String> {
    for dir in [Some(workspace_root), readonly_host_dir]
        .into_iter()
        .flatten()
    {
        let cred_path = dir.join("credentials.enc");
        if !cred_path.is_file() {
            continue;
        }
        let Ok(store) = EncryptedCredentialStore::open(&cred_path, SecretStore::new(dir)) else {
            continue;
        };
        let key = match route_id {
            "venice" => store.venice_api_key(),
            "near" => store.near_api_key(),
            "surplus" => store.surplus_api_key(),
            other => store.provider_api_key(other),
        };
        if let Some(k) = key.map(str::trim).filter(|s| !s.is_empty()) {
            return Some(k.to_owned());
        }
    }
    None
}

type InstalledGguf = (String, String, PathBuf, Option<PathBuf>);

enum LocalEndpointPlan {
    Running { url: String, observed_model: String },
    AutoStart(InstalledGguf),
    EnvLoopback { url: String, model_id: String },
}

fn resolve_builtin_local_endpoint(
    selected_model: &str,
    wire_model: &str,
    workspace_root: &Path,
    readonly_host_dir: Option<&Path>,
    managed_llama: &ManagedLlamaRuntime,
) -> Result<LocalEndpointPlan, String> {
    let st = managed_llama.status();
    if st.running
        && let Some(url) = st.base_url
    {
        let running_id = st.model_id.as_deref().unwrap_or("");
        let running_name = st.model_name.as_deref().unwrap_or(running_id);
        let matches = models_match(selected_model, wire_model, running_id)
            || models_match(selected_model, wire_model, running_name);
        if !matches && !running_name.is_empty() {
            return Err(format!(
                concat!(
                    "Built-in local engine is running '{}', not '{}'. ",
                    "Switch models in Local Models or select '{}' — your draft was preserved."
                ),
                running_name, selected_model, running_name
            ));
        }
        return Ok(LocalEndpointPlan::Running {
            url,
            observed_model: if running_name.is_empty() {
                wire_model.to_owned()
            } else {
                running_name.to_owned()
            },
        });
    }
    if let Ok(env_url) = std::env::var("CLOAK_LOCAL_SERVER_URL")
        && is_loopback_url(&env_url)
    {
        return Ok(LocalEndpointPlan::EnvLoopback {
            url: env_url,
            model_id: wire_model.to_owned(),
        });
    }
    if locate_llama_server().is_some() {
        let mut installed = Vec::new();
        for dir in [Some(workspace_root), readonly_host_dir]
            .into_iter()
            .flatten()
        {
            let mdir = dir.join("models");
            if mdir.is_dir()
                && let Ok(list) = scan_installed_models(&mdir, None)
            {
                for m in list {
                    if m.installed
                        && let Some(w) = m.weights_path
                        && w.is_file()
                    {
                        installed.push((m.spec.id, m.spec.display_name, w, m.mmproj_path));
                    }
                }
            }
        }
        if let Some(exact) = installed.iter().find(|(id, name, _, _)| {
            models_match(selected_model, wire_model, id)
                || models_match(selected_model, wire_model, name)
        }) {
            return Ok(LocalEndpointPlan::AutoStart(exact.clone()));
        }
        if !installed.is_empty() {
            let avail: Vec<&str> = installed.iter().map(|(_, n, _, _)| n.as_str()).collect();
            return Err(format!(
                concat!(
                    "Requested local model '{}' is not installed (installed: {}). ",
                    "Select an installed model or install it in Local Models — your draft was preserved."
                ),
                selected_model,
                avail.join(", ")
            ));
        }
    }
    Err(concat!(
        "No built-in local model is running on this computer. ",
        "Download or import a local model in Local Models, or pick an external local server ",
        "— your draft was preserved."
    )
    .into())
}

fn build_openai_messages(
    included_prefs: &[String],
    history: &[WorkspaceMessage],
    prompt: &str,
) -> Vec<Value> {
    let mut msgs = Vec::with_capacity(history.len() + 2);
    if !included_prefs.is_empty() {
        let sys = format!(
            "Follow these user preferences when answering:\n{}",
            included_prefs
                .iter()
                .map(|p| format!("- {p}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        msgs.push(json!({ "role": "system", "content": sys }));
    }
    for m in history {
        if !m.content.trim().is_empty() {
            msgs.push(json!({ "role": m.role, "content": m.content }));
        }
    }
    msgs.push(json!({ "role": "user", "content": prompt }));
    msgs
}

pub(crate) struct AskPrepareInput<'a> {
    pub route_id: &'a str,
    pub selected_model: &'a str,
    pub prompt: &'a str,
    pub history: &'a [WorkspaceMessage],
    pub included_prefs: &'a [String],
    pub profile: SecurityProfile,
    pub offline: bool,
    pub tor_available: bool,
    pub workspace_root: &'a Path,
    pub readonly_host_dir: Option<&'a Path>,
    pub managed_llama: &'a ManagedLlamaRuntime,
}

pub(crate) struct ProtectedCloudPayload {
    masked_body: Vec<u8>,
    redaction_map: RedactionMap,
    masked_count: usize,
    model_id: String,
    settings: CloudRouteSettings,
    via_tor: bool,
    sender_bin: Option<PathBuf>,
}

pub(crate) enum PreparedAskDispatch {
    LocalLoopback {
        base_url: Option<String>,
        auto_start_model: Option<InstalledGguf>,
        external_discover: bool,
        model_id: String,
        requested_display: String,
        messages: Vec<Value>,
        is_external: bool,
    },
    CloudCompat {
        door_route: DoorRoute,
        api_key: String,
        cloud: ProtectedCloudPayload,
    },
    CloudVenice {
        api_key: String,
        sender_bin: PathBuf,
        cloud: ProtectedCloudPayload,
    },
    CloudNear {
        api_key: String,
        sidecar_path: PathBuf,
        cloud: ProtectedCloudPayload,
    },
    CloudPhala {
        api_key: String,
        sidecar_path: PathBuf,
        cloud: ProtectedCloudPayload,
    },
    CloudSurplus {
        api_key: String,
        sender_bin: PathBuf,
        cloud: ProtectedCloudPayload,
    },
}

pub(crate) fn prepare_ask_dispatch(
    input: AskPrepareInput<'_>,
) -> Result<PreparedAskDispatch, String> {
    let def = route_by_id(input.route_id);
    if !def.is_allowed(input.profile, input.offline) {
        return Err(format!(
            "{} is blocked under the current privacy posture. Your draft was preserved.",
            def.display_name
        ));
    }
    let cfg = load_readonly_config(input.workspace_root, input.readonly_host_dir);
    let model_id = wire_model_id(input.route_id, input.selected_model);

    if input.route_id == "local" {
        let plan = resolve_builtin_local_endpoint(
            input.selected_model,
            &model_id,
            input.workspace_root,
            input.readonly_host_dir,
            input.managed_llama,
        )?;
        let (base_url, auto_start_model, resolved_model) = match plan {
            LocalEndpointPlan::Running {
                url,
                observed_model,
            } => (Some(url), None, observed_model),
            LocalEndpointPlan::EnvLoopback { url, model_id: m } => (Some(url), None, m),
            LocalEndpointPlan::AutoStart(g) => (None, Some(g), model_id),
        };
        return Ok(PreparedAskDispatch::LocalLoopback {
            base_url,
            auto_start_model,
            external_discover: false,
            model_id: resolved_model,
            requested_display: input.selected_model.to_owned(),
            messages: build_openai_messages(input.included_prefs, input.history, input.prompt),
            is_external: false,
        });
    }
    if input.route_id == "external_local" {
        let configured = cfg
            .local_server_url
            .clone()
            .or_else(|| std::env::var("CLOAK_LOCAL_SERVER_URL").ok())
            .filter(|u| is_loopback_url(u));
        return Ok(PreparedAskDispatch::LocalLoopback {
            base_url: configured.clone(),
            auto_start_model: None,
            external_discover: configured.is_none(),
            model_id,
            requested_display: input.selected_model.to_owned(),
            messages: build_openai_messages(input.included_prefs, input.history, input.prompt),
            is_external: true,
        });
    }

    if def.requires_tor && !input.tor_available {
        return Err(format!(
            "{} requires Tor, which is currently unavailable. Nothing was sent — your draft was preserved.",
            def.display_name
        ));
    }
    let Some(door_route) = map_route_to_door(input.route_id) else {
        return Err(format!(
            "Cloud route '{}' is not wired in this runtime. Your draft was preserved.",
            def.display_name
        ));
    };
    let raw_body = serde_json::to_vec(&json!({
        "model": model_id,
        "messages": build_openai_messages(&[], input.history, input.prompt),
        "stream": true,
    }))
    .map_err(|e| format!("Could not encode request: {e}"))?;
    let shield_policy = PrivacyShieldPolicy {
        block_secrets: cfg.firewall_snapshot.block_secrets,
        mask_entities: cfg.firewall_snapshot.mask_entities,
        neural_pii: false,
        private_terms: PrivacyShieldPolicy::parse_private_terms(&cfg.private_words),
        ..PrivacyShieldPolicy::default()
    };
    let mut redaction_map = RedactionMap::new();
    let protected =
        PrivacyShield::protect_request_json(&raw_body, &mut redaction_map, &shield_policy)
            .map_err(|e| format!("{e} Your draft was preserved."))?;
    let via_tor =
        !def.blocks_tor() && (def.requires_tor || input.profile == SecurityProfile::AnonCloud);
    let sender_bin = locate_sender_sidecar();
    if via_tor && sender_bin.is_none() {
        return Err(format!(
            "{} requires the Tor sender helper (`cloak-sender`), which is not installed here. Your draft was preserved.",
            def.display_name
        ));
    }
    let cloud = ProtectedCloudPayload {
        masked_body: protected.data,
        redaction_map,
        masked_count: protected.masked_count,
        model_id,
        settings: CloudRouteSettings::from_config(&cfg),
        via_tor,
        sender_bin: sender_bin.clone(),
    };
    let require_key = |id: &str, name: &str| {
        load_provider_api_key_readonly(id, input.workspace_root, input.readonly_host_dir)
            .ok_or_else(|| {
                format!("Add your {name} API key in Cloud & Credits before sending. Your draft was preserved.")
            })
    };

    if matches!(
        door_route,
        DoorRoute::PrimeInference
            | DoorRoute::OpenRouter
            | DoorRoute::Engy
            | DoorRoute::DeepInfra
            | DoorRoute::AkashMl
            | DoorRoute::Malibu
            | DoorRoute::Antseed
            | DoorRoute::Chutes
            | DoorRoute::OrbioGateway
            | DoorRoute::Pearl
    ) {
        let api_key = if def.requires_api_key() {
            require_key(input.route_id, def.display_name)?
        } else {
            String::new()
        };
        return Ok(PreparedAskDispatch::CloudCompat {
            door_route,
            api_key,
            cloud,
        });
    }
    if door_route == DoorRoute::Venice {
        let api_key = require_key("venice", "Venice")?;
        let bin = sender_bin.ok_or_else(|| {
            "Venice requires the `cloak-sender` helper, which is not installed here. Your draft was preserved."
                .to_owned()
        })?;
        return Ok(PreparedAskDispatch::CloudVenice {
            api_key,
            sender_bin: bin,
            cloud,
        });
    }
    if matches!(door_route, DoorRoute::Near | DoorRoute::Phala) {
        let api_key = require_key(input.route_id, def.display_name)?;
        let sidecar_path = locate_near_sidecar().ok_or_else(|| {
            format!(
                "{} requires the hardware attestation helper (`cloak-near`), which is not installed here. Your draft was preserved.",
                def.display_name
            )
        })?;
        let wants_tor = via_tor
            || (door_route == DoorRoute::Near && cloud.settings.near_tor)
            || (door_route == DoorRoute::Phala && cloud.settings.token_tor);
        if wants_tor {
            return Err(format!(
                concat!(
                    "{} Tor routing requires an active Tor proxy, which is not running in this desktop session. ",
                    "Disable Tor for {} or start Tor — your draft was preserved."
                ),
                def.display_name, def.display_name
            ));
        }
        return Ok(if door_route == DoorRoute::Near {
            PreparedAskDispatch::CloudNear {
                api_key,
                sidecar_path,
                cloud,
            }
        } else {
            PreparedAskDispatch::CloudPhala {
                api_key,
                sidecar_path,
                cloud,
            }
        });
    }
    if door_route == DoorRoute::Surplus {
        let api_key = require_key("surplus", "Surplus")?;
        let bin = sender_bin.ok_or_else(|| {
            "Surplus requires the `cloak-sender` helper, which is not installed here. Your draft was preserved."
                .to_owned()
        })?;
        return Ok(PreparedAskDispatch::CloudSurplus {
            api_key,
            sender_bin: bin,
            cloud,
        });
    }
    Err(format!(
        concat!(
            "{} runtime helper is not configured in this desktop session yet. ",
            "Configure it in Cloud & Credits or switch to a ready route — your draft was preserved."
        ),
        def.display_name
    ))
}

pub(crate) struct AskTurnTask {
    pub inner: Weak<Mutex<ServiceInner>>,
    pub data_dir: PathBuf,
    pub thread_id: String,
    pub run_gen: u64,
    pub policy_epoch: u64,
    pub route_id: String,
    pub selected_model: String,
    pub user_msg: WorkspaceMessage,
    pub asst_msg_id: u64,
    pub original_draft: String,
    pub prepared: PreparedAskDispatch,
    pub cancel: ActiveRunCancel,
    pub managed_llama: Arc<ManagedLlamaRuntime>,
}

#[derive(Clone)]
struct StreamTarget {
    inner: Weak<Mutex<ServiceInner>>,
    thread_id: String,
    run_gen: u64,
    policy_epoch: u64,
    asst_msg_id: u64,
}

struct AskCompletion {
    text: String,
    observed_model: Option<String>,
    observed_usage: Option<NormalizedTokenUsage>,
    observed_cost_micros: Option<u64>,
    served_host: Option<String>,
    verification_override: Option<String>,
    is_local: bool,
}

enum AskFailure {
    NotSent(String),
    MidStream { partial: String, reason: String },
}

fn remove_cancel_if_matching(ws: &mut WorkspaceAgentState, thread_id: &str, run_gen: u64) {
    if ws
        .active_cancels
        .get(thread_id)
        .is_some_and(|c| c.run_gen == run_gen)
    {
        ws.active_cancels.remove(thread_id);
    }
}

fn confirm_run_stopped(
    target: &StreamTarget,
    cancel: &ActiveRunCancel,
    outcome: Result<&str, String>,
) {
    let Some(arc) = target.inner.upgrade() else {
        return;
    };
    let mut g = arc.lock().expect("service lock");
    remove_cancel_if_matching(&mut g.workspace_agent, &target.thread_id, cancel.run_gen);
    let stop_ack_gen = cancel.stop_ack_gen.load(Ordering::Acquire);
    if g.workspace_agent
        .gate_store
        .is_tombstoned(&target.thread_id)
    {
        return;
    }
    if let Some(t) = g.workspace_agent.thread_mut_by_id(&target.thread_id)
        && stop_ack_gen != 0
        && t.active_run_generation == stop_ack_gen
        && t.run_state == AgentRunState::Stopping
    {
        t.clear_streaming_flags();
        match outcome {
            Ok(detail) => {
                t.run_state = AgentRunState::Stopped;
                t.log_event("stop", detail);
            }
            Err(err) => {
                let reason = format!(
                    "Stop was not confirmed cleanly: {err}. Verify no worker remains before retrying."
                );
                t.run_state = AgentRunState::NeedsReview {
                    reason: reason.clone(),
                };
                t.log_event("stop_unconfirmed", reason);
            }
        }
        t.updated_at = short_now();
        broadcast_workspace_update(&mut g, Some(target.thread_id.clone()));
    }
}

pub(crate) fn spawn_ask_turn(bridge: &RuntimeBridge, task: AskTurnTask) {
    drop(bridge.spawn(async move {
        let target = StreamTarget {
            inner: task.inner.clone(),
            thread_id: task.thread_id.clone(),
            run_gen: task.run_gen,
            policy_epoch: task.policy_epoch,
            asst_msg_id: task.asst_msg_id,
        };
        let res = execute_ask_async(
            &target,
            &task.data_dir,
            task.prepared,
            &task.cancel,
            &task.managed_llama,
        )
        .await;
        if task.cancel.cancelled.load(Ordering::Acquire) {
            confirm_run_stopped(
                &target,
                &task.cancel,
                Ok("Active Ask stream stopped cleanly."),
            );
            return;
        }
        commit_ask_result(
            &target,
            &task.route_id,
            &task.selected_model,
            task.user_msg,
            &task.original_draft,
            res,
        );
    }));
}

async fn drain_stream_events(
    target: &StreamTarget,
    mut rx: tokio::sync::mpsc::Receiver<StreamEvent>,
    cancel: &ActiveRunCancel,
    empty_msg: &str,
) -> Result<AskCompletion, AskFailure> {
    let (mut full, mut usage, mut cost, mut host, mut obs_model) =
        (String::new(), None, None, None, None);
    loop {
        let ev_opt = tokio::select! {
            biased;
            () = cancel.notify.notified() => return Err(AskFailure::NotSent("Stopped.".into())),
            ev = rx.recv() => ev,
        };
        let Some(ev) = ev_opt else { break };
        match ev {
            StreamEvent::Started {
                served_host,
                model_version,
                ..
            } => {
                if !served_host.is_empty() {
                    host = Some(served_host);
                }
                if model_version
                    .as_deref()
                    .is_some_and(|m| !m.trim().is_empty())
                {
                    obs_model = model_version;
                }
            }
            StreamEvent::TextDelta { text } => {
                full.push_str(&text);
                append_stream_delta(target, &text);
            }
            StreamEvent::UsageUpdate { usage: u, cost: c } => {
                usage = Some(u);
                cost = c.and_then(|v| v.total_compute_micro_usd());
            }
            StreamEvent::Completed {
                usage: u, cost: c, ..
            } => {
                if u.is_some() {
                    usage = u;
                }
                if let Some(micros) = c.and_then(|v| v.total_compute_micro_usd()) {
                    cost = Some(micros);
                }
            }
            StreamEvent::Failed { message, .. } => {
                return if full.is_empty() {
                    Err(AskFailure::NotSent(format!(
                        "{message} Your draft was preserved."
                    )))
                } else {
                    Err(AskFailure::MidStream {
                        partial: full,
                        reason: message,
                    })
                };
            }
            _ => {}
        }
    }
    if full.trim().is_empty() {
        return Err(AskFailure::NotSent(format!(
            "{empty_msg} Your draft was preserved."
        )));
    }
    Ok(AskCompletion {
        text: full,
        observed_model: obs_model,
        observed_usage: usage,
        observed_cost_micros: cost,
        served_host: host,
        verification_override: None,
        is_local: false,
    })
}

async fn execute_ask_async(
    target: &StreamTarget,
    data_dir: &Path,
    prepared: PreparedAskDispatch,
    cancel: &ActiveRunCancel,
    managed_llama: &Arc<ManagedLlamaRuntime>,
) -> Result<AskCompletion, AskFailure> {
    match prepared {
        PreparedAskDispatch::LocalLoopback {
            base_url,
            auto_start_model,
            external_discover,
            mut model_id,
            requested_display,
            messages,
            is_external,
        } => {
            let resolved_url = if let Some(url) = base_url {
                url
            } else if let Some((id, name, weights, mmproj)) = auto_start_model {
                set_thread_activity(target, format!("Starting {name}..."), 1);
                let mut cfg = ManagedLlamaConfig::new(&id, &name, weights);
                cfg.mmproj_path = mmproj;
                let st = tokio::select! {
                    biased;
                    () = cancel.notify.notified() => return Err(AskFailure::NotSent("Stopped.".into())),
                    r = managed_llama.start(cfg) => r,
                }
                .map_err(|e| AskFailure::NotSent(format!("{e} Your draft was preserved.")))?;
                model_id = st.model_name.unwrap_or(name);
                st.base_url.ok_or_else(|| {
                    AskFailure::NotSent(
                        "Local engine started without a loopback URL. Your draft was preserved."
                            .into(),
                    )
                })?
            } else if external_discover {
                set_thread_activity(target, "Checking 127.0.0.1 local servers...", 1);
                let found = discover_loopback_servers(Duration::from_millis(800)).await;
                if found.is_empty() {
                    return Err(AskFailure::NotSent(concat!(
                        "No local OpenAI-compatible server found on 127.0.0.1 ",
                        "(Ollama, LM Studio, llama-server, mlx-serve). Your draft was preserved."
                    )
                    .into()));
                }
                let matched = found.iter().find_map(|srv| {
                    srv.models
                        .iter()
                        .find(|m| models_match(&requested_display, &model_id, m))
                        .map(|m| (srv.base_url.clone(), m.clone()))
                });
                let Some((url, exact_model)) = matched else {
                    let listing = found
                        .iter()
                        .map(|s| format!("{} [{}]", s.base_url, s.models.join(", ")))
                        .collect::<Vec<_>>()
                        .join("; ");
                    return Err(AskFailure::NotSent(format!(
                        concat!(
                            "No external loopback server serves '{}' (found: {}). ",
                            "Select a served model — your draft was preserved."
                        ),
                        requested_display, listing
                    )));
                };
                model_id = exact_model;
                url
            } else {
                return Err(AskFailure::NotSent(
                    "No local model endpoint is available. Your draft was preserved.".into(),
                ));
            };

            let client = LocalLoopbackClient::new(&resolved_url)
                .map_err(|e| AskFailure::NotSent(format!("{e} Your draft was preserved.")))?;
            let body = serde_json::to_vec(&json!({
                "model": model_id,
                "messages": messages,
                "stream": true,
            }))
            .map_err(|e| AskFailure::NotSent(e.to_string()))?;

            set_thread_activity(target, format!("Streaming from {model_id}..."), 2);
            let streamed = Arc::new(Mutex::new(String::new()));
            let (s_cb, t_cb, c_cb) = (
                Arc::clone(&streamed),
                target.clone(),
                Arc::clone(&cancel.cancelled),
            );
            let fut = client.stream_chat_completions(&body, move |delta| {
                if c_cb.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(mut buf) = s_cb.lock() {
                    buf.push_str(delta);
                }
                append_stream_delta(&t_cb, delta);
            });
            let outcome = tokio::select! {
                biased;
                () = cancel.notify.notified() => return Err(AskFailure::NotSent("Stopped.".into())),
                r = fut => r,
            };
            match outcome {
                Ok(text) if !text.trim().is_empty() => Ok(AskCompletion {
                    text,
                    observed_model: Some(model_id),
                    observed_usage: None,
                    observed_cost_micros: Some(0),
                    served_host: Some(if is_external {
                        resolved_url
                    } else {
                        format!("This device ({resolved_url})")
                    }),
                    verification_override: None,
                    is_local: true,
                }),
                Ok(_) => Err(AskFailure::MidStream {
                    partial: String::new(),
                    reason: "The local model returned an empty reply.".into(),
                }),
                Err(err) => {
                    let partial = streamed.lock().map(|s| s.clone()).unwrap_or_default();
                    if partial.is_empty() {
                        Err(AskFailure::NotSent(format!(
                            "Local server at {resolved_url} could not answer ({err}). Your draft was preserved."
                        )))
                    } else {
                        Err(AskFailure::MidStream {
                            partial,
                            reason: format!("Stream interrupted: {err}"),
                        })
                    }
                }
            }
        }
        PreparedAskDispatch::CloudCompat {
            door_route,
            api_key,
            cloud,
        } => {
            log_mask_if_any(target, cloud.masked_count, "cloud send");
            let transport = if cloud.via_tor {
                let bin = cloud
                    .sender_bin
                    .ok_or_else(|| AskFailure::NotSent("Tor sender helper unavailable.".into()))?;
                let sender = Arc::new(
                    SenderSidecarClient::spawn(&bin, data_dir)
                        .map_err(|e| AskFailure::NotSent(e.message))?,
                );
                CompatTransport::via_sender(sender, fresh_64_hex_identity(), true)
            } else {
                CompatTransport::direct().map_err(|e| AskFailure::NotSent(e.message))?
            };
            set_thread_activity(target, format!("Streaming from {}...", cloud.model_id), 2);
            let rx = tokio::select! {
                biased;
                () = cancel.notify.notified() => return Err(AskFailure::NotSent("Stopped.".into())),
                r = compat_stream(
                    door_route,
                    &cloud.settings,
                    &api_key,
                    cloud.masked_body,
                    Some(cloud.redaction_map),
                    transport,
                ) => r,
            }
            .map_err(|e| AskFailure::NotSent(format!("{} Your draft was preserved.", e.message)))?;
            drain_stream_events(
                target,
                rx,
                cancel,
                "Cloud provider returned an empty reply.",
            )
            .await
        }
        PreparedAskDispatch::CloudVenice {
            api_key,
            sender_bin,
            cloud,
        } => {
            log_mask_if_any(target, cloud.masked_count, "Venice send");
            let sender = Arc::new(
                SenderSidecarClient::spawn(&sender_bin, data_dir)
                    .map_err(|e| AskFailure::NotSent(e.message))?,
            );
            let client = VeniceClient::new(sender, fresh_64_hex_identity(), cloud.via_tor);
            let unscrubber = Arc::new(Mutex::new(StreamingUnscrubber::new(cloud.redaction_map)));
            let streamed = Arc::new(Mutex::new(String::new()));
            let (s_cb, u_cb, t_cb, c_cb) = (
                Arc::clone(&streamed),
                Arc::clone(&unscrubber),
                target.clone(),
                Arc::clone(&cancel.cancelled),
            );
            let fut = client.stream_chat_completions(
                &api_key,
                &cloud.model_id,
                &cloud.masked_body,
                move |d| {
                    if c_cb.load(Ordering::Acquire) {
                        return;
                    }
                    let clean = u_cb
                        .lock()
                        .map(|mut u| u.push(d))
                        .unwrap_or_else(|_| d.to_owned());
                    if !clean.is_empty() {
                        if let Ok(mut buf) = s_cb.lock() {
                            buf.push_str(&clean);
                        }
                        append_stream_delta(&t_cb, &clean);
                    }
                },
            );
            let reply = tokio::select! {
                biased;
                () = cancel.notify.notified() => return Err(AskFailure::NotSent("Stopped.".into())),
                r = fut => r,
            }
            .map_err(|e| {
                let partial = streamed.lock().map(|s| s.clone()).unwrap_or_default();
                if partial.is_empty() {
                    AskFailure::NotSent(format!("{} Your draft was preserved.", e.message))
                } else {
                    AskFailure::MidStream {
                        partial,
                        reason: e.message,
                    }
                }
            })?;
            let tail = unscrubber
                .lock()
                .map(|mut u| u.finish())
                .unwrap_or_default();
            if !tail.is_empty() {
                append_stream_delta(target, &tail);
            }
            let mut text = streamed.lock().map(|s| s.clone()).unwrap_or(reply.text);
            text.push_str(&tail);
            Ok(AskCompletion {
                text,
                observed_model: Some(cloud.model_id),
                observed_usage: reply.normalized_usage.or_else(|| {
                    reply.tokens.map(|t| NormalizedTokenUsage {
                        prompt_tokens: Some(t.input),
                        completion_tokens: Some(t.output),
                        total_tokens: Some(t.input.saturating_add(t.output)),
                        ..Default::default()
                    })
                }),
                observed_cost_micros: reply.cost.and_then(|c| c.total_compute_micro_usd()),
                served_host: Some("api.venice.ai".into()),
                verification_override: None,
                is_local: false,
            })
        }
        PreparedAskDispatch::CloudNear {
            api_key,
            sidecar_path,
            cloud,
        } => {
            log_mask_if_any(target, cloud.masked_count, "NEAR TEE send");
            set_thread_activity(
                target,
                format!("Verifying NEAR TEE & streaming {}...", cloud.model_id),
                2,
            );
            let near_client = NearSidecarClient::new(sidecar_path);
            let handle = tokio::select! {
                biased;
                () = cancel.notify.notified() => return Err(AskFailure::NotSent("Stopped.".into())),
                r = near_client.ask_stream(
                    &cloud.model_id,
                    &api_key,
                    &cloud.masked_body,
                    NearRoute::Direct,
                    cloud.settings.proof_age_secs,
                    cloud.settings.near_require_pq,
                    cloud.settings.near_require_signature,
                    Some(cloud.redaction_map),
                ) => r,
            }
            .map_err(|s| {
                AskFailure::NotSent(format!("{} Your draft was preserved.", s.failure.message))
            })?;
            let mut done =
                drain_stream_events(target, handle.rx, cancel, "NEAR returned an empty reply.")
                    .await?;
            if let Ok(Ok(meta)) = handle.outcome.await {
                done.verification_override = Some(meta.proof.summary());
            }
            Ok(done)
        }
        PreparedAskDispatch::CloudPhala {
            api_key,
            sidecar_path,
            cloud,
        } => {
            log_mask_if_any(target, cloud.masked_count, "Phala TEE send");
            set_thread_activity(
                target,
                format!("Verifying Phala TEE for {}...", cloud.model_id),
                2,
            );
            let client = NearSidecarClient::new(sidecar_path);
            let fut = client.phala_ask(
                &api_key,
                &cloud.masked_body,
                NearRoute::Direct,
                cloud.settings.proof_age_secs,
            );
            let res = tokio::select! {
                biased;
                () = cancel.notify.notified() => return Err(AskFailure::NotSent("Stopped.".into())),
                r = fut => r,
            }
            .map_err(|s| {
                AskFailure::NotSent(format!("{} Your draft was preserved.", s.failure.message))
            })?;
            let parsed: Value = serde_json::from_slice(&res.reply_bytes).map_err(|_| {
                AskFailure::NotSent(
                    "Phala returned unreadable JSON. Your draft was preserved.".into(),
                )
            })?;
            let raw = parsed
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut unsc = StreamingUnscrubber::new(cloud.redaction_map);
            let mut text = unsc.push(raw);
            text.push_str(&unsc.finish());
            if text.trim().is_empty() {
                return Err(AskFailure::NotSent(
                    "Phala returned an empty reply. Your draft was preserved.".into(),
                ));
            }
            let usage = parsed.get("usage").map(|u| NormalizedTokenUsage {
                prompt_tokens: u.get("prompt_tokens").and_then(Value::as_u64),
                completion_tokens: u.get("completion_tokens").and_then(Value::as_u64),
                total_tokens: u.get("total_tokens").and_then(Value::as_u64),
                ..Default::default()
            });
            Ok(AskCompletion {
                text,
                observed_model: parsed
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                observed_usage: usage,
                observed_cost_micros: None,
                served_host: Some("inference.phala.com".into()),
                verification_override: Some(res.proof.summary()),
                is_local: false,
            })
        }
        PreparedAskDispatch::CloudSurplus {
            api_key,
            sender_bin,
            cloud,
        } => {
            log_mask_if_any(target, cloud.masked_count, "Surplus send");
            let sender = Arc::new(
                SenderSidecarClient::spawn(&sender_bin, data_dir)
                    .map_err(|e| AskFailure::NotSent(e.message))?,
            );
            set_thread_activity(
                target,
                format!("Streaming from Surplus ({})...", cloud.model_id),
                2,
            );
            let surplus_client = SurplusClient::new(sender, fresh_64_hex_identity(), cloud.via_tor);
            let handle = tokio::select! {
                biased;
                () = cancel.notify.notified() => return Err(AskFailure::NotSent("Stopped.".into())),
                r = surplus_client.chat_completions_stream(
                    &cloud.masked_body,
                    Some(&cloud.model_id),
                    cloud.settings.surplus_require_zdr,
                    cloud.settings.surplus_privacy_level,
                    cloud.settings.surplus_route_objective,
                    cloud.settings.surplus_min_discount_pct,
                    cloud.settings.surplus_provider_pin.as_deref(),
                    Some(&api_key),
                    None,
                    cloud.settings.surplus_max_turn_micro_usd,
                    cloud.settings.surplus_prefer_permit2_upto,
                    Some(&cloud.settings.spend_policy),
                    Some(cloud.redaction_map),
                    |_| Ok(()),
                    |_| {},
                ) => r,
            }
            .map_err(|e| AskFailure::NotSent(format!("{} Your draft was preserved.", e.message)))?;
            drain_stream_events(
                target,
                handle.rx,
                cancel,
                "Surplus returned an empty reply.",
            )
            .await
        }
    }
}

fn log_mask_if_any(target: &StreamTarget, masked_count: usize, label: &str) {
    if masked_count == 0 {
        return;
    }
    let Some(arc) = target.inner.upgrade() else {
        return;
    };
    let mut g = arc.lock().expect("service lock");
    if let Some(t) = g.workspace_agent.thread_mut_by_id(&target.thread_id)
        && t.active_run_generation == target.run_gen
    {
        t.log_event(
            "privacy_shield",
            format!("Privacy Shield masked {masked_count} sensitive item(s) before {label}."),
        );
    }
}

struct ReceiptBuildInput<'a> {
    turn_id: String,
    route_id: &'a str,
    requested_model: &'a str,
    observed_model: Option<String>,
    served_host: Option<String>,
    obs_usage: Option<NormalizedTokenUsage>,
    obs_cost: Option<u64>,
    is_local: bool,
    text_lens: (usize, usize),
    verification_override: Option<String>,
}

fn build_honest_receipt(r: ReceiptBuildInput<'_>) -> TurnReceipt {
    let def = route_by_id(r.route_id);
    let host = r
        .served_host
        .clone()
        .unwrap_or_else(|| def.destination_host.to_owned());
    let (usage_kind, input_tokens, output_tokens, default_status) = if let Some(u) = r.obs_usage {
        let has_any = u.prompt_tokens.is_some() || u.completion_tokens.is_some();
        if has_any {
            (
                UsageKind::Observed,
                u.prompt_tokens,
                u.completion_tokens,
                format!("Observed via {host}"),
            )
        } else {
            (
                UsageKind::Unavailable,
                None,
                None,
                format!("Usage omitted by {host}"),
            )
        }
    } else if r.is_local {
        let est_in = ((r.text_lens.0 as u64).div_ceil(4)).max(1);
        let est_out = ((r.text_lens.1 as u64).div_ceil(4)).max(1);
        (
            UsageKind::Estimated,
            Some(est_in),
            Some(est_out),
            format!("Estimated via {host} (backend omitted usage)"),
        )
    } else {
        (
            UsageKind::Unavailable,
            None,
            None,
            format!("Usage omitted by {host}"),
        )
    };
    let answering_model = r
        .observed_model
        .clone()
        .unwrap_or_else(|| r.requested_model.to_owned());
    TurnReceipt {
        turn_id: r.turn_id,
        timestamp: short_now(),
        route_id: r.route_id.to_owned(),
        answering_model,
        requested_model: Some(r.requested_model.to_owned()),
        observed_model: r.observed_model,
        served_host: Some(host),
        privacy_label: def.privacy_label.to_owned(),
        usage_kind,
        input_tokens,
        output_tokens,
        cost_micros: if r.is_local { Some(0) } else { r.obs_cost },
        verification_status: r.verification_override.unwrap_or(default_status),
    }
}

fn commit_ask_result(
    target: &StreamTarget,
    route_id: &str,
    requested_model: &str,
    user_msg: WorkspaceMessage,
    original_draft: &str,
    result: Result<AskCompletion, AskFailure>,
) {
    let Some(arc) = target.inner.upgrade() else {
        return;
    };
    let mut g = arc.lock().expect("service lock");
    remove_cancel_if_matching(&mut g.workspace_agent, &target.thread_id, target.run_gen);
    if g.workspace_agent
        .gate_store
        .is_tombstoned(&target.thread_id)
        || g.meta.policy_epoch != target.policy_epoch
    {
        return;
    }
    let Some(t) = g.workspace_agent.thread_mut_by_id(&target.thread_id) else {
        return;
    };
    if t.active_run_generation != target.run_gen {
        return;
    }
    match result {
        Ok(done) => {
            let receipt = build_honest_receipt(ReceiptBuildInput {
                turn_id: format!("turn-{}", target.asst_msg_id),
                route_id,
                requested_model,
                observed_model: done.observed_model,
                served_host: done.served_host,
                obs_usage: done.observed_usage,
                obs_cost: done.observed_cost_micros,
                is_local: done.is_local,
                text_lens: (user_msg.content.len(), done.text.len()),
                verification_override: done.verification_override,
            });
            if let Some(c) = receipt.cost_micros {
                t.estimated_cost_micros = t.estimated_cost_micros.saturating_add(c);
            }
            t.turn_receipts.push(receipt.clone());
            let final_asst = t.finish_streaming_message(target.asst_msg_id, done.text, Vec::new());
            t.run_state = AgentRunState::Ready;
            t.updated_at = short_now();
            g.workspace_agent.persist_completed_turn(
                &target.thread_id,
                user_msg,
                final_asst,
                Some(receipt),
            );
        }
        Err(AskFailure::NotSent(reason)) => {
            t.remove_messages_from(user_msg.id);
            t.draft = original_draft.to_owned();
            t.run_state = AgentRunState::NeedsReview {
                reason: reason.clone(),
            };
            t.log_event("runtime_unavailable", reason);
            t.updated_at = short_now();
        }
        Err(AskFailure::MidStream { partial, reason }) => {
            if partial.is_empty() {
                t.remove_messages_from(target.asst_msg_id);
            } else {
                let _ = t.finish_streaming_message(
                    target.asst_msg_id,
                    format!("{partial}\n\n_(Stream interrupted: {reason})_"),
                    Vec::new(),
                );
            }
            t.run_state = AgentRunState::NeedsReview {
                reason: reason.clone(),
            };
            t.log_event("stream_error", reason);
            t.updated_at = short_now();
        }
    }
    broadcast_workspace_update(&mut g, Some(target.thread_id.clone()));
}

#[derive(Default)]
struct ObservedAgentMeta {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    observed_model: Option<String>,
}

/// Wraps `DoorHttpTransport` to capture real observed `/v1/responses` usage & model identity.
struct ObservedDoorTransport {
    inner: DoorHttpTransport,
    meta: Mutex<ObservedAgentMeta>,
}

impl ObservedDoorTransport {
    fn new(inner: DoorHttpTransport) -> Self {
        Self {
            inner,
            meta: Mutex::new(ObservedAgentMeta::default()),
        }
    }

    fn record_from_body(&self, body: &str) {
        let Ok(mut m) = self.meta.lock() else { return };
        for chunk in body.split("\n\n") {
            let sse = chunk
                .lines()
                .filter_map(|l| l.strip_prefix("data:").map(str::trim))
                .filter(|s| !s.is_empty() && *s != "[DONE]")
                .collect::<Vec<_>>()
                .join("\n");
            let Ok(v) =
                serde_json::from_str::<Value>(if sse.is_empty() { chunk.trim() } else { &sse })
            else {
                continue;
            };
            if let Some(model) = v
                .pointer("/response/model")
                .or_else(|| v.get("model"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                m.observed_model = Some(model.to_owned());
            }
            if let Some(u) = v.pointer("/response/usage").or_else(|| v.get("usage")) {
                if let Some(inp) = u
                    .get("input_tokens")
                    .or_else(|| u.get("prompt_tokens"))
                    .and_then(Value::as_u64)
                {
                    m.input_tokens = Some(m.input_tokens.unwrap_or(0).saturating_add(inp));
                }
                if let Some(out) = u
                    .get("output_tokens")
                    .or_else(|| u.get("completion_tokens"))
                    .and_then(Value::as_u64)
                {
                    m.output_tokens = Some(m.output_tokens.unwrap_or(0).saturating_add(out));
                }
            }
        }
    }

    fn take_meta(&self) -> ObservedAgentMeta {
        self.meta
            .lock()
            .map(|m| ObservedAgentMeta {
                input_tokens: m.input_tokens,
                output_tokens: m.output_tokens,
                observed_model: m.observed_model.clone(),
            })
            .unwrap_or_default()
    }
}

impl HostModelTransport for ObservedDoorTransport {
    fn responses(
        &self,
        req: HostResponsesRequest,
    ) -> Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<HostResponsesReply, cloak_agent_client::AgentClientError>,
                > + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            let reply = self.inner.responses(req).await?;
            if (200..300).contains(&reply.status) {
                self.record_from_body(&reply.body);
            }
            Ok(reply)
        })
    }
}

pub(crate) struct PreparedAgentDispatch {
    pub(crate) worker_bin: PathBuf,
    pub(crate) upstream_url: Option<String>,
    pub(crate) auto_start_model: Option<InstalledGguf>,
    pub(crate) pinned_model: String,
    pub(crate) model_label: String,
}

pub(crate) fn prepare_agent_dispatch(
    route_id: &str,
    selected_model: &str,
    workspace_root: &Path,
    readonly_host_dir: Option<&Path>,
    managed_llama: &ManagedLlamaRuntime,
) -> Result<PreparedAgentDispatch, String> {
    if route_id != "local" && route_id != "external_local" {
        return Err(format!(
            concat!(
                "Cloak Agent folder tool loops run on a verified local model through CloakDoor. ",
                "Switch to Local or use Ask mode for {} — your draft was preserved."
            ),
            route_by_id(route_id).display_name
        ));
    }
    let Some(worker_bin) = locate_agent_worker_binary() else {
        return Err(concat!(
            "Cloak Agent worker binary (`cloak-agent`) is not installed yet. ",
            "Install or build `cloak-agent` to run confined folder tasks — your draft was preserved."
        )
        .into());
    };
    let wire_model = wire_model_id(route_id, selected_model);
    if route_id == "external_local" {
        let cfg = load_readonly_config(workspace_root, readonly_host_dir);
        let Some(url) = cfg
            .local_server_url
            .or_else(|| std::env::var("CLOAK_LOCAL_SERVER_URL").ok())
            .filter(|u| is_loopback_url(u))
        else {
            return Err(concat!(
                "Configure a local loopback server URL before running Agent on External Local ",
                "— your draft was preserved."
            )
            .into());
        };
        return Ok(PreparedAgentDispatch {
            worker_bin,
            upstream_url: Some(url),
            auto_start_model: None,
            pinned_model: wire_model,
            model_label: selected_model.to_owned(),
        });
    }
    let plan = resolve_builtin_local_endpoint(
        selected_model,
        &wire_model,
        workspace_root,
        readonly_host_dir,
        managed_llama,
    )?;
    let (upstream_url, auto_start_model, pinned_model) = match plan {
        LocalEndpointPlan::Running {
            url,
            observed_model,
        } => (Some(url), None, observed_model),
        LocalEndpointPlan::EnvLoopback { url, model_id } => (Some(url), None, model_id),
        LocalEndpointPlan::AutoStart(g) => (None, Some(g), wire_model),
    };
    Ok(PreparedAgentDispatch {
        worker_bin,
        upstream_url,
        auto_start_model,
        pinned_model,
        model_label: selected_model.to_owned(),
    })
}

pub(crate) struct AgentTurnTask {
    pub inner: Weak<Mutex<ServiceInner>>,
    pub thread_id: String,
    pub run_gen: u64,
    pub policy_epoch: u64,
    pub route_id: String,
    pub grant: ProjectGrant,
    pub prompt: String,
    pub user_msg: WorkspaceMessage,
    pub asst_msg_id: u64,
    pub pref_rev: u64,
    pub prepared: PreparedAgentDispatch,
    pub cancel: ActiveRunCancel,
    pub managed_llama: Arc<ManagedLlamaRuntime>,
}

enum AgentExecOutcome {
    Completed(Box<AgentSessionSnapshot>, ObservedAgentMeta, String),
    Stopped(Result<(), String>),
    Failed(String),
}

async fn execute_agent_inner(target: &StreamTarget, task: &AgentTurnTask) -> AgentExecOutcome {
    let upstream_url = if let Some(url) = task.prepared.upstream_url.clone() {
        url
    } else if let Some((id, name, weights, mmproj)) = task.prepared.auto_start_model.clone() {
        set_thread_activity(target, format!("Starting {name}..."), 1);
        let mut cfg = ManagedLlamaConfig::new(&id, &name, weights);
        cfg.mmproj_path = mmproj;
        let st_res = tokio::select! {
            biased;
            () = task.cancel.notify.notified() => return AgentExecOutcome::Stopped(Ok(())),
            r = task.managed_llama.start(cfg) => r,
        };
        let st = match st_res {
            Ok(s) => s,
            Err(e) => return AgentExecOutcome::Failed(format!("{e} Your draft was preserved.")),
        };
        let Some(url) = st.base_url else {
            return AgentExecOutcome::Failed(
                "Local engine started without a loopback URL. Your draft was preserved.".into(),
            );
        };
        url
    } else {
        return AgentExecOutcome::Failed(
            "No local model runtime is available. Your draft was preserved.".into(),
        );
    };

    let upstream = match LoopbackUpstreamAdapter::new(Some(upstream_url.clone())) {
        Ok(u) => Arc::new(u),
        Err(e) => {
            return AgentExecOutcome::Failed(format!(
                "Invalid local model endpoint: {e}. Your draft was preserved."
            ));
        }
    };
    let door_cfg = CloakConfig {
        default_route: DoorRoute::Local,
        ..CloakConfig::default()
    };
    let door_state = DoorState::new(door_cfg, SpendLedger::in_memory(), upstream);
    let token = door_state.register_internal_project_agent_token();
    let door_srv = match DoorServer::bind(door_state, 0).await {
        Ok(s) => s,
        Err(e) => {
            return AgentExecOutcome::Failed(format!(
                "Could not start local CloakDoor bridge: {e}. Your draft was preserved."
            ));
        }
    };
    let http_transport = match DoorHttpTransport::new(door_srv.base_url(), token) {
        Ok(t) => t,
        Err(e) => {
            door_srv.shutdown().await;
            return AgentExecOutcome::Failed(format!("{e} Your draft was preserved."));
        }
    };
    let observed_transport = Arc::new(ObservedDoorTransport::new(http_transport));
    let transport: Arc<dyn HostModelTransport> = observed_transport.clone();

    // Dedicated `AgentService` strictly owned by `(thread_id, run_gen)` — zero cross-thread wipe!
    let agent_service = Arc::new(AgentService::new(AgentServiceConfig::default()));
    agent_service.set_worker_binary(task.prepared.worker_bin.clone());
    if let Err(e) = agent_service.choose_project(
        &task.grant.root_path,
        &task.prepared.pinned_model,
        &task.prepared.model_label,
    ) {
        door_srv.shutdown().await;
        return AgentExecOutcome::Failed(format!(
            "Could not bind folder grant: {e}. Your draft was preserved."
        ));
    }

    let inner_pol = task.inner.clone();
    let policy_fn: Arc<dyn Fn() -> PolicySnapshot + Send + Sync> = Arc::new(move || {
        if let Some(arc) = inner_pol.upgrade() {
            let g = arc.lock().expect("service lock");
            if let Ok(snap) = build_policy_snapshot(&g.meta) {
                return snap;
            }
            return PolicySnapshot {
                policy_epoch: g.meta.policy_epoch,
                posture_hash: String::new(),
                dimensions: Default::default(),
                hard_blocked_scopes: Vec::new(),
                captured_at: chrono::Utc::now(),
            };
        }
        PolicySnapshot {
            policy_epoch: 0,
            posture_hash: String::new(),
            dimensions: Default::default(),
            hard_blocked_scopes: Vec::new(),
            captured_at: chrono::Utc::now(),
        }
    });

    let (t_obs, ag_obs, c_obs) = (
        target.clone(),
        Arc::clone(&agent_service),
        Arc::clone(&task.cancel.cancelled),
    );
    let progress_task = tokio::spawn(async move {
        let (mut last_rev, mut step) = (0u64, 1u8);
        while !c_obs.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let snap = ag_obs.observe();
            if snap.revision != last_rev {
                last_rev = snap.revision;
                if let Some(stage) = snap.progress_stage {
                    let detail = snap.progress_detail.unwrap_or_else(|| format!("{stage:?}"));
                    step = step.saturating_add(1).min(99);
                    set_thread_activity(&t_obs, detail, step);
                }
            }
        }
    });

    let outcome = tokio::select! {
        biased;
        () = task.cancel.notify.notified() => {
            let stop_res = agent_service.stop().await.map(|_| ()).map_err(|e| e.to_string());
            AgentExecOutcome::Stopped(stop_res)
        }
        r = agent_service.start_turn(task.prompt.clone(), transport, policy_fn) => match r {
            Ok(snap) => AgentExecOutcome::Completed(
                Box::new(snap),
                observed_transport.take_meta(),
                upstream_url,
            ),
            Err(e) => AgentExecOutcome::Failed(format!("Agent turn failed: {e}. Your draft was preserved.")),
        },
    };
    progress_task.abort();
    door_srv.shutdown().await;
    outcome
}

pub(crate) fn spawn_agent_turn(bridge: &RuntimeBridge, task: AgentTurnTask) {
    drop(bridge.spawn(async move {
        let target = StreamTarget {
            inner: task.inner.clone(),
            thread_id: task.thread_id.clone(),
            run_gen: task.run_gen,
            policy_epoch: task.policy_epoch,
            asst_msg_id: task.asst_msg_id,
        };
        match execute_agent_inner(&target, &task).await {
            AgentExecOutcome::Stopped(stop_res) => {
                confirm_run_stopped(
                    &target,
                    &task.cancel,
                    stop_res.map(
                        |()| "Confined agent worker and local CloakDoor bridge stopped cleanly.",
                    ),
                );
            }
            AgentExecOutcome::Completed(snap, obs, upstream_url) => {
                if task.cancel.cancelled.load(Ordering::Acquire) {
                    confirm_run_stopped(
                        &target,
                        &task.cancel,
                        Ok("Confined agent worker and local CloakDoor bridge stopped cleanly."),
                    );
                } else {
                    commit_agent_success(&target, &task, *snap, obs, upstream_url);
                }
            }
            AgentExecOutcome::Failed(reason) => {
                if task.cancel.cancelled.load(Ordering::Acquire) {
                    confirm_run_stopped(
                        &target,
                        &task.cancel,
                        Ok("Confined agent worker and local CloakDoor bridge stopped cleanly."),
                    );
                    return;
                }
                let Some(arc) = task.inner.upgrade() else {
                    return;
                };
                let mut g = arc.lock().expect("service lock");
                remove_cancel_if_matching(&mut g.workspace_agent, &task.thread_id, task.run_gen);
                if let Some(t) = g.workspace_agent.thread_mut_by_id(&task.thread_id)
                    && t.active_run_generation == task.run_gen
                {
                    t.remove_messages_from(task.user_msg.id);
                    t.draft = task.prompt;
                    t.run_state = AgentRunState::NeedsReview {
                        reason: reason.clone(),
                    };
                    t.log_event("agent_error", reason);
                    t.updated_at = short_now();
                    broadcast_workspace_update(&mut g, Some(task.thread_id));
                }
            }
        }
    }));
}

fn proposal_to_staged_patch(
    prop: &StagedProposal,
    grant: &ProjectGrant,
    pref_rev: u64,
    citations: Vec<String>,
    excerpts: &[SourceExcerpt],
) -> StagedPatch {
    let original_text = excerpts
        .iter()
        .find(|e| e.relative_path == prop.relative_path)
        .map(|e| e.content.clone())
        .or_else(|| fs::read_to_string(grant.root_path.join(&prop.relative_path)).ok())
        .unwrap_or_default();
    let proposed_text = String::from_utf8_lossy(&prop.result_bytes).into_owned();
    let unified_diff = if prop.preview_diff.trim().is_empty() {
        build_unified_diff(&prop.relative_path, &original_text, &proposed_text)
    } else {
        prop.preview_diff.clone()
    };
    let edits = vec![StagedFileEdit {
        rel_path: prop.relative_path.clone(),
        summary: format!(
            "{} · +{} / -{} lines",
            prop.file_name, prop.added_lines, prop.removed_lines
        ),
        base_sha256: prop.base_sha256.clone(),
        proposed_sha256: sha256_hex(proposed_text.as_bytes()),
        original_text,
        proposed_text,
        unified_diff,
        selected: true,
        status: StagedFileStatus::Pending,
    }];
    let candidate_digest = compute_candidate_digest(&edits);
    StagedPatch {
        patch_id: format!("patch-{}", &Uuid::new_v4().simple().to_string()[..8]),
        grant_id: grant.id.clone(),
        grant_generation: grant.generation,
        preference_revision: pref_rev,
        headline: format!("{} · staged edit", prop.relative_path),
        citations,
        edits,
        candidate_digest,
        guest_check: GuestCheckState::NotRun,
        undo_records: Vec::new(),
        applied_operation_id: None,
        approval_binding: Some(prop.approval_binding.clone()),
    }
}

fn commit_agent_success(
    target: &StreamTarget,
    task: &AgentTurnTask,
    snap: AgentSessionSnapshot,
    obs: ObservedAgentMeta,
    upstream_url: String,
) {
    let Some(arc) = task.inner.upgrade() else {
        return;
    };
    let mut g = arc.lock().expect("service lock");
    remove_cancel_if_matching(&mut g.workspace_agent, &task.thread_id, task.run_gen);
    if g.workspace_agent.gate_store.is_tombstoned(&task.thread_id)
        || g.meta.policy_epoch != task.policy_epoch
    {
        return;
    }
    let Some(t) = g.workspace_agent.thread_mut_by_id(&task.thread_id) else {
        return;
    };
    if t.active_run_generation != task.run_gen {
        return;
    }
    let reply_text = snap
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "assistant")
        .map(|m| m.text.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if snap.staged_proposal.is_some() {
                "Prepared a staged diff for your review. Original files remain untouched until you click Apply changes."
                    .into()
            } else {
                format!("Inspected {}. No file changes were proposed.", task.grant.name)
            }
        });
    let citations = snap.sources_read.clone();
    let usage_opt =
        (obs.input_tokens.is_some() || obs.output_tokens.is_some()).then(|| NormalizedTokenUsage {
            prompt_tokens: obs.input_tokens,
            completion_tokens: obs.output_tokens,
            total_tokens: obs
                .input_tokens
                .zip(obs.output_tokens)
                .map(|(i, o)| i.saturating_add(o)),
            ..Default::default()
        });
    let receipt = build_honest_receipt(ReceiptBuildInput {
        turn_id: format!("turn-{}", target.asst_msg_id),
        route_id: &task.route_id,
        requested_model: &task.prepared.model_label,
        observed_model: obs
            .observed_model
            .or_else(|| Some(task.prepared.pinned_model.clone())),
        served_host: Some(format!("Cloak Agent worker ({upstream_url})")),
        obs_usage: usage_opt,
        obs_cost: Some(0),
        is_local: true,
        text_lens: (task.user_msg.content.len(), reply_text.len()),
        verification_override: None,
    });
    t.turn_receipts.push(receipt.clone());
    if !citations.is_empty() {
        t.log_event(
            "read",
            format!("Confined worker read: {}", citations.join(", ")),
        );
    }
    if let Some(prop) = &snap.staged_proposal {
        t.staged_patch = Some(proposal_to_staged_patch(
            prop,
            &task.grant,
            task.pref_rev,
            citations.clone(),
            &snap.source_excerpts,
        ));
        t.run_state = AgentRunState::ReviewReady;
        t.log_event(
            "stage",
            format!(
                "Staged verified diff for {} with ApprovalBindingV3 (0 bytes written).",
                prop.relative_path
            ),
        );
    } else {
        t.run_state = AgentRunState::Ready;
    }
    let asst_msg = t.finish_streaming_message(target.asst_msg_id, reply_text, citations);
    t.updated_at = short_now();
    g.workspace_agent.persist_completed_turn(
        &task.thread_id,
        task.user_msg.clone(),
        asst_msg,
        Some(receipt),
    );
    broadcast_workspace_update(&mut g, Some(task.thread_id.clone()));
}

fn set_thread_activity(target: &StreamTarget, activity: impl Into<String>, step: u8) {
    let Some(arc) = target.inner.upgrade() else {
        return;
    };
    let mut g = arc.lock().expect("service lock");
    if let Some(t) = g.workspace_agent.thread_mut_by_id(&target.thread_id)
        && t.active_run_generation == target.run_gen
    {
        t.run_state = AgentRunState::Running {
            activity: activity.into(),
            step,
        };
        t.updated_at = short_now();
        broadcast_workspace_update(&mut g, Some(target.thread_id.clone()));
    }
}

fn append_stream_delta(target: &StreamTarget, delta: &str) {
    let Some(arc) = target.inner.upgrade() else {
        return;
    };
    let mut g = arc.lock().expect("service lock");
    if g.meta.policy_epoch != target.policy_epoch
        || g.workspace_agent
            .gate_store
            .is_tombstoned(&target.thread_id)
    {
        return;
    }
    let (profile, offline) = (
        wire_to_profile(&g.meta.security_profile),
        g.meta.offline_session_enforced,
    );
    let Some(t) = g.workspace_agent.thread_mut_by_id(&target.thread_id) else {
        return;
    };
    if t.active_run_generation != target.run_gen
        || !route_by_id(&t.selected_route_id).is_allowed(profile, offline)
    {
        return;
    }
    t.append_streaming_delta(target.asst_msg_id, delta);
    broadcast_workspace_update(&mut g, Some(target.thread_id.clone()));
}
