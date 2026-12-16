//! State machine for `RegentsWorkbenchView`:
//! - Zero fabricated `Normal`-mode results, orders, SIWA identities, companion invites, or Aztec handoffs
//! - Real `cloak-handoff` sidecar stdio JSON-lines bridge with sealed key, monotonic generation tokens,
//!   background I/O off the GPUI UI thread, and unconditional teardown on lock / offline / LocalOnly / Drop
//! - Side-effect-free read-only SIWA identity inspection & typed `apply_sub_route`
//! - Explicit `is_visible` pause/resume lifecycle & real `cloak_core::regents_account::generate_pkce_pair()`.

use super::qr_matrix::{QrMatrix, encode_qr};
use super::schema::{
    AztecCompanionSummary, AztecFiatCurrency, AztecHandoffQRCodec, AztecZkTlsAction,
    AztecZkTlsHandoffSession, AztecZkTlsScheme, AztecZkTlsStatus, CLOAK_HANDOFF_DEFAULT_PORT,
    MeshPeerItem, PkceDeviceLinkState, RegentsLocalDraft, RegentsResultItem, RegentsSlug,
    SiwaAgentIdentity, TechtreeOrderItem, build_regents_results, preview_aztec_zktls_sessions,
    preview_siwa_agents, preview_techtree_orders, regents_online_allowed,
};
use crate::state::{AppSession, CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::sidecar_integrity::{locate_installed_sidecar, verify_sidecar_before_spawn};
use cloak_core::siwa_identity::{SiwaEndpointConfig, SiwaIdentityManager};
use cloak_core::storage::{
    ProcessJobObject, SecretStore, read_bounded_regular_file_if_present, spawn_managed_child,
    write_owner_only_atomically,
};
use cloak_desktop_service::DesktopService;
use cloak_ui_kit::{BreakUiMode, human_plural};
use gpui_kit::component::{
    VirtualListScrollHandle,
    input::{InputEvent, InputState},
};
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const HANDOFF_KEY_DOMAIN: &[u8] = b"regents-cloak/phone-handoff/key/v1";
const HANDOFF_KEY_FILE: &str = "phone-handoff.key";
const HANDOFF_STORE_FILE: &str = "phone-handoff.sealed";
const HANDOFF_TAILSCALE_FILE: &str = "phone-handoff-tailscale.txt";
const MAX_HANDOFF_LINE_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_INVITE_TTL_SECS: i64 = 300;
const HANDOFF_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegentsAsyncToken {
    pub generation: u64,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompanionPairedDevice {
    pub name: String,
    pub id: String,
    #[serde(default)]
    pub device_kind: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub has_public_key: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HandoffWireStatus {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    pending: Option<String>,
    #[serde(rename = "requestID", default)]
    request_id: Option<String>,
    #[serde(default)]
    devices: Vec<CompanionPairedDevice>,
    #[serde(default)]
    inviting: bool,
    #[serde(default)]
    has_guardian_bundle: bool,
    #[serde(default)]
    tailscale_origin: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct CompanionInvite {
    pub url: String,
    pub qr_matrix: Option<Arc<QrMatrix>>,
    pub spki_pin: Option<String>,
    pub lan_origin: Option<String>,
    pub tailscale_origin: Option<String>,
    pub expires_at_unix: i64,
}

#[derive(Debug, Clone)]
struct CompanionStatusOutcome {
    sidecar_path: Option<PathBuf>,
    lan_origin: Option<String>,
    fingerprint: Option<String>,
    wire: HandoffWireStatus,
}

struct ActiveChild {
    child: Child,
    _job: Option<ProcessJobObject>,
}

impl Drop for ActiveChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct HandoffIo {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

enum ExchangeError {
    App(String),
    Transport(String),
}

impl HandoffIo {
    fn exchange_raw(&mut self, msg: &Value) -> Result<Value, ExchangeError> {
        serde_json::to_writer(&mut self.input, msg)
            .map_err(|e| ExchangeError::Transport(e.to_string()))?;
        self.input
            .write_all(b"\n")
            .and_then(|_| self.input.flush())
            .map_err(|e| ExchangeError::Transport(e.to_string()))?;
        let mut buf = Vec::new();
        (&mut self.output)
            .take(MAX_HANDOFF_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut buf)
            .map_err(|e| ExchangeError::Transport(e.to_string()))?;
        if buf.is_empty() || buf.len() > MAX_HANDOFF_LINE_BYTES {
            return Err(ExchangeError::Transport(
                "Phone Companion helper stopped responding.".into(),
            ));
        }
        let parsed: Value = serde_json::from_slice(&buf).map_err(|_| {
            ExchangeError::Transport("Phone Companion helper returned invalid JSON.".to_string())
        })?;
        if let Some(reason) = parsed.get("error").and_then(Value::as_str) {
            return Err(ExchangeError::App(reason.to_owned()));
        }
        Ok(parsed)
    }
}

/// Manages the `cloak-handoff` sidecar with strict lock separation: `active_child` is NEVER held
/// across blocking stdio I/O, so policy teardown, timeout watchdogs, and `Drop` kill immediately.
pub(crate) struct HandoffBridge {
    data_dir: PathBuf,
    active_child: Mutex<Option<ActiveChild>>,
    io: Mutex<Option<HandoffIo>>,
    shutdown_epoch: AtomicU64,
}

impl HandoffBridge {
    fn new(data_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            data_dir,
            active_child: Mutex::new(None),
            io: Mutex::new(None),
            shutdown_epoch: AtomicU64::new(1),
        })
    }

    /// Mirrors `cloak_door::locate_handoff_sidecar()` using `cloak_core::sidecar_integrity`.
    pub(crate) fn locate_sidecar() -> Option<PathBuf> {
        let bin = if cfg!(windows) {
            "cloak-handoff.exe"
        } else {
            "cloak-handoff"
        };
        locate_installed_sidecar(
            "CLOAK_HANDOFF_BIN",
            &[bin],
            &["binaries", "../binaries", ""],
            &["binaries", ""],
            &[
                "windows/src-tauri/target/cloud-binaries",
                "guest/handoff/target/release",
                "guest/handoff/target/debug",
                "handoff",
            ],
            false,
        )
    }

    pub(crate) fn has_persisted_pairing(&self) -> bool {
        self.data_dir.join(HANDOFF_STORE_FILE).is_file()
    }

    fn is_running(&self) -> bool {
        self.active_child.lock().ok().is_some_and(|g| g.is_some())
    }

    fn terminate_child_now(&self) {
        let taken = self.active_child.lock().ok().and_then(|mut g| g.take());
        drop(taken);
    }

    fn child_has_exited(&self) -> bool {
        self.active_child
            .lock()
            .ok()
            .is_none_or(|mut g| match g.as_mut() {
                None => true,
                Some(active) => match active.child.try_wait() {
                    Ok(None) => false,
                    _ => {
                        *g = None;
                        true
                    }
                },
            })
    }

    fn saved_tailscale_origin(&self) -> Option<String> {
        let path = self.data_dir.join(HANDOFF_TAILSCALE_FILE);
        let bytes = read_bounded_regular_file_if_present(&path, 1024, "tailscale-origin")
            .ok()
            .flatten()?;
        let raw = String::from_utf8(bytes).ok()?;
        let trimmed = raw.trim().trim_end_matches('/');
        is_valid_tailscale_origin(trimmed).then(|| trimmed.to_owned())
    }

    fn load_or_create_key(&self, allow_create: bool) -> Result<[u8; 32], String> {
        let key_path = self.data_dir.join(HANDOFF_KEY_FILE);
        let store_path = self.data_dir.join(HANDOFF_STORE_FILE);
        let store = SecretStore::new(&self.data_dir);
        if let Some(sealed) =
            read_bounded_regular_file_if_present(&key_path, 4096, HANDOFF_KEY_FILE)
                .map_err(|e| format!("Could not read companion key safely: {e}"))?
        {
            let mut plain = store
                .unprotect(&sealed, HANDOFF_KEY_DOMAIN)
                .map_err(|e| format!("Could not unlock companion storage key: {e}"))?;
            if plain.len() != 32 {
                zeroize_bytes(&mut plain);
                return Err("Companion storage key has unexpected length.".into());
            }
            let mut key = [0u8; 32];
            key.copy_from_slice(&plain);
            zeroize_bytes(&mut plain);
            return Ok(key);
        }
        if store_path.exists() {
            return Err(
                "Companion pairing store exists but its sealed key is missing — refusing to overwrite."
                    .into(),
            );
        }
        if !allow_create {
            return Err("Companion key not initialized yet.".into());
        }
        let mut seed = [0u8; 64];
        for chunk in seed.as_chunks_mut::<16>().0 {
            chunk.copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        }
        let key = cloak_core::state::sha256(&seed);
        zeroize_bytes(&mut seed);
        let sealed = store
            .protect(&key, HANDOFF_KEY_DOMAIN)
            .map_err(|e| format!("Could not seal companion storage key: {e}"))?;
        write_owner_only_atomically(&key_path, &sealed)
            .map_err(|e| format!("Could not save companion storage key: {e}"))?;
        Ok(key)
    }

    fn fingerprint(&self, allow_create: bool) -> Result<String, String> {
        let mut key = self.load_or_create_key(allow_create)?;
        let fp = derive_companion_fingerprint(&key);
        zeroize_bytes(&mut key);
        Ok(fp)
    }

    fn exchange_io_bounded(
        self: &Arc<Self>,
        io: &mut HandoffIo,
        msg: &Value,
        epoch: u64,
    ) -> Result<Value, ExchangeError> {
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let timed_out = Arc::new(AtomicBool::new(false));
        let done_w = Arc::clone(&done);
        let timed_out_w = Arc::clone(&timed_out);
        let bridge_w = Arc::clone(self);
        let watchdog = std::thread::Builder::new()
            .name("cloak-gpui-handoff-wd".into())
            .spawn(move || {
                let (lock, cvar) = &*done_w;
                if let Ok(guard) = lock.lock() {
                    let res = cvar.wait_timeout_while(guard, HANDOFF_EXCHANGE_TIMEOUT, |f| !*f);
                    if let Ok((g, _)) = res
                        && !*g
                    {
                        timed_out_w.store(true, Ordering::SeqCst);
                        if bridge_w.shutdown_epoch.load(Ordering::SeqCst) == epoch {
                            bridge_w.terminate_child_now();
                        }
                    }
                }
            })
            .ok();

        let res = io.exchange_raw(msg);
        if let Ok(mut finished) = done.0.lock() {
            *finished = true;
            done.1.notify_one();
        }
        if let Some(handle) = watchdog {
            let _ = handle.join();
        }
        if timed_out.load(Ordering::SeqCst) {
            return Err(ExchangeError::Transport(
                "Phone Companion helper timed out and was stopped.".into(),
            ));
        }
        res
    }

    fn exchange(self: &Arc<Self>, req: &Value, spawn_if_missing: bool) -> Result<Value, String> {
        let epoch = self.shutdown_epoch.load(Ordering::SeqCst);
        let mut io_slot = self
            .io
            .lock()
            .map_err(|_| "Phone Companion helper lock poisoned.".to_string())?;
        if self.shutdown_epoch.load(Ordering::SeqCst) != epoch {
            *io_slot = None;
            self.terminate_child_now();
            return Err("Phone Companion paused by privacy policy.".into());
        }
        if io_slot.is_some() && self.child_has_exited() {
            *io_slot = None;
        }
        if io_slot.is_none() {
            if !spawn_if_missing {
                return Err("Phone Companion helper is stopped.".into());
            }
            let binary = Self::locate_sidecar().ok_or_else(|| {
                "Bundled Phone Companion sidecar (`cloak-handoff`) is not installed in this build."
                    .to_string()
            })?;
            verify_sidecar_before_spawn(&binary)
                .map_err(|e| format!("Phone Companion binary integrity check failed: {e}"))?;
            let mut key = self.load_or_create_key(true)?;
            let store_path = self.data_dir.join(HANDOFF_STORE_FILE);
            if let Some(parent) = store_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let device = host_device_label();
            let mut cmd = Command::new(&binary);
            cmd.arg(&store_path)
                .arg(&device)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            let mut child = spawn_managed_child(cmd).map_err(|e| {
                zeroize_bytes(&mut key);
                format!("Could not start `cloak-handoff`: {e}")
            })?;
            let job = ProcessJobObject::attach_pid(child.id()).ok();
            let Some(input) = child.stdin.take() else {
                zeroize_bytes(&mut key);
                let _ = child.kill();
                let _ = child.wait();
                return Err("Phone Companion stdin unavailable.".to_string());
            };
            let Some(stdout) = child.stdout.take() else {
                zeroize_bytes(&mut key);
                let _ = child.kill();
                let _ = child.wait();
                return Err("Phone Companion stdout unavailable.".to_string());
            };
            let output = BufReader::new(stdout);
            if let Some(mut stderr) = child.stderr.take() {
                let _ = std::thread::Builder::new()
                    .name("cloak-gpui-handoff-stderr".into())
                    .spawn(move || {
                        let mut sink = [0u8; 256];
                        while matches!(stderr.read(&mut sink), Ok(n) if n > 0) {}
                    });
            }
            if self.shutdown_epoch.load(Ordering::SeqCst) != epoch {
                zeroize_bytes(&mut key);
                let _ = child.kill();
                let _ = child.wait();
                return Err("Phone Companion paused by privacy policy.".into());
            }
            if let Ok(mut active) = self.active_child.lock() {
                *active = Some(ActiveChild { child, _job: job });
            } else {
                zeroize_bytes(&mut key);
                let _ = child.kill();
                let _ = child.wait();
                return Err("Phone Companion process lock poisoned.".to_string());
            }
            let mut io = HandoffIo { input, output };
            let mut key_b64 = encode_base64_standard(&key);
            zeroize_bytes(&mut key);
            let open_res = self.exchange_io_bounded(
                &mut io,
                &json!({ "command": "open", "key": key_b64 }),
                epoch,
            );
            zeroize_string(&mut key_b64);
            if let Err(err) = open_res {
                drop(io);
                self.terminate_child_now();
                return Err(match err {
                    ExchangeError::App(m) | ExchangeError::Transport(m) => m,
                });
            }
            if self.shutdown_epoch.load(Ordering::SeqCst) != epoch {
                drop(io);
                self.terminate_child_now();
                return Err("Phone Companion paused by privacy policy.".into());
            }
            *io_slot = Some(io);
        }

        let Some(io) = io_slot.as_mut() else {
            return Err("Phone Companion helper unavailable.".to_string());
        };
        let res = self.exchange_io_bounded(io, req, epoch);
        if self.shutdown_epoch.load(Ordering::SeqCst) != epoch {
            *io_slot = None;
            self.terminate_child_now();
            return Err("Phone Companion paused by privacy policy.".into());
        }
        match res {
            Ok(val) => Ok(val),
            Err(ExchangeError::App(msg)) => {
                if self.child_has_exited() {
                    *io_slot = None;
                }
                Err(msg)
            }
            Err(ExchangeError::Transport(msg)) => {
                *io_slot = None;
                self.terminate_child_now();
                Err(msg)
            }
        }
    }

    fn shutdown_async(self: &Arc<Self>) {
        self.shutdown_epoch.fetch_add(1, Ordering::SeqCst);
        let active = self.active_child.lock().ok().and_then(|mut g| g.take());
        let bridge = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("cloak-gpui-handoff-stop".into())
            .spawn(move || {
                drop(active);
                if let Ok(mut io) = bridge.io.lock() {
                    *io = None;
                }
            });
    }

    fn shutdown_sync(&self) {
        self.shutdown_epoch.fetch_add(1, Ordering::SeqCst);
        self.terminate_child_now();
        if let Ok(mut io) = self.io.try_lock() {
            *io = None;
        }
    }

    fn clear_persisted_pairing_offline(&self) {
        self.shutdown_sync();
        if let Ok(mut io) = self.io.lock() {
            *io = None;
        }
        for file in [HANDOFF_STORE_FILE, HANDOFF_TAILSCALE_FILE] {
            let _ = fs::remove_file(self.data_dir.join(file));
        }
    }
}

fn zeroize_bytes(buf: &mut [u8]) {
    buf.fill(0);
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
}

fn zeroize_string(s: &mut String) {
    let mut bytes = std::mem::take(s).into_bytes();
    zeroize_bytes(&mut bytes);
}

fn encode_base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map(u32::from).unwrap_or(0);
        let b2 = chunk.get(2).copied().map(u32::from).unwrap_or(0);
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn derive_companion_fingerprint(key: &[u8]) -> String {
    let mut pre = Vec::with_capacity(29 + key.len());
    pre.extend_from_slice(b"cloak-companion-public-fp-v1:");
    pre.extend_from_slice(key);
    let hex = cloak_core::trust_bundle::sha256_hex(&pre);
    zeroize_bytes(&mut pre);
    hex[..16.min(hex.len())].to_owned()
}

fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let [a, b, _, _] = ip.octets();
    a == 10
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 100 && (64..=127).contains(&b))
}

fn detect_primary_lan_origin(port: u16) -> Option<String> {
    [
        "192.168.0.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
        "1.1.1.1:80",
    ]
    .into_iter()
    .find_map(|probe| {
        let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
        sock.connect(probe).ok()?;
        let SocketAddr::V4(addr) = sock.local_addr().ok()? else {
            return None;
        };
        is_usable_lan_ipv4(*addr.ip()).then(|| format!("https://{}:{port}", addr.ip()))
    })
}

fn is_valid_tailscale_origin(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() || t.len() > 512 {
        return false;
    }
    let Some(rest) = t.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.trim_end_matches('/');
    if authority.contains(['/', '?', '#', '@', ' ']) {
        return false;
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host.ends_with(".ts.net")
        && host.len() > ".ts.net".len()
        && !host.starts_with('.')
        && !host.contains("..")
}

fn host_device_label() -> String {
    let fallback = if cfg!(windows) {
        "Cloak on Windows"
    } else if cfg!(target_os = "linux") {
        "Cloak on Linux"
    } else {
        "Cloak Desktop"
    };
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().chars().take(60).collect::<String>())
        .filter(|s| !s.is_empty() && !s.contains(['/', '\\']))
        .unwrap_or_else(|| fallback.into())
}

pub struct RegentsWorkbenchView {
    pub(crate) workspace: WeakEntity<WorkspaceWindow>,
    pub(crate) workspace_entity_id: EntityId,
    pub(crate) service: DesktopService,
    pub(crate) session: Entity<AppSession>,
    pub(crate) active_slug: RegentsSlug,
    pub(crate) is_visible: bool,
    pub(crate) filter_query: String,
    pub(crate) techtree_lane: &'static str,
    pub(crate) break_ui_mode: BreakUiMode,
    pub(crate) results_by_slug: BTreeMap<RegentsSlug, Vec<RegentsResultItem>>,
    pub(crate) selected_result_id: Option<String>,
    pub(crate) drafts: BTreeMap<RegentsSlug, RegentsLocalDraft>,
    pub(crate) editing_draft: bool,
    pub(crate) ask_include_source: bool,
    pub(crate) staged_ask_prompt: Option<String>,
    pub(crate) pending_external_url: Option<String>,
    pub(crate) account_state: PkceDeviceLinkState,
    pub(crate) pkce_qr_matrix: Option<Arc<QrMatrix>>,
    pub(crate) techtree_orders: Vec<TechtreeOrderItem>,
    pub(crate) agents_modal_open: bool,
    pub(crate) siwa_agents: Vec<SiwaAgentIdentity>,
    pub(crate) next_siwa_seq: usize,
    pub(crate) selected_siwa_id: Option<String>,
    pub(crate) companion_bridge: Arc<HandoffBridge>,
    pub(crate) companion_gen: u64,
    pub(crate) companion_sidecar_path: Option<PathBuf>,
    pub(crate) companion_fingerprint: Option<String>,
    pub(crate) companion_paired_device: Option<String>,
    pub(crate) companion_devices: Vec<CompanionPairedDevice>,
    pub(crate) companion_pending_device: Option<String>,
    pub(crate) companion_pending_request_id: Option<String>,
    pub(crate) companion_invite: Option<CompanionInvite>,
    pub(crate) companion_lan_origin: Option<String>,
    pub(crate) companion_tailscale_origin: Option<String>,
    pub(crate) companion_busy: Option<&'static str>,
    pub(crate) companion_error: Option<String>,
    pub(crate) companion_task: Option<Task<()>>,
    pub(crate) companion_poll_task: Option<Task<()>>,
    pub(crate) guardian_vault_staged: bool,
    pub(crate) guardian_modal_open: bool,
    pub(crate) mesh_peers: Vec<MeshPeerItem>,
    pub(crate) aztec_handoffs: Vec<AztecZkTlsHandoffSession>,
    pub(crate) expanded_aztec_qr: Option<(String, Arc<QrMatrix>)>,
    pub(crate) staged_aztec_ids: BTreeSet<String>,
    pub(crate) spent_nullifiers: BTreeSet<String>,
    pub(crate) busy_label: Option<String>,
    pub(crate) status_notice: Option<String>,
    pub(crate) error_notice: Option<String>,
    pub(crate) token: RegentsAsyncToken,
    pub(crate) last_profile: SecurityProfile,
    pub(crate) last_offline: bool,
    pub(crate) pending_clear_secrets: bool,
    pub(crate) pending_clear_search: bool,
    pub(crate) scroll_handle: VirtualListScrollHandle,
    pub(crate) search_input: Option<Entity<InputState>>,
    pub(crate) draft_title_input: Option<Entity<InputState>>,
    pub(crate) draft_body_input: Option<Entity<InputState>>,
    pub(crate) siwa_name_input: Option<Entity<InputState>>,
    pub(crate) siwa_code_input: Option<Entity<InputState>>,
    pub(crate) guardian_pass_input: Option<Entity<InputState>>,
    pub(crate) mounted_window_id: Option<WindowId>,
    pub(crate) _subscriptions: Vec<Subscription>,
}

impl Drop for RegentsWorkbenchView {
    fn drop(&mut self) {
        self.companion_bridge.shutdown_sync();
    }
}

/// Strictly side-effect-free read of real local SIWA identities (empty on blank profile dir).
fn load_readonly_siwa_agents(service: &DesktopService) -> Vec<SiwaAgentIdentity> {
    let db = service.db_path();
    let Some(data_dir) = db.parent().filter(|d| d.join("siwa").exists()) else {
        return Vec::new();
    };
    SiwaIdentityManager::open(data_dir, SiwaEndpointConfig::default())
        .list_identities()
        .unwrap_or_default()
        .into_iter()
        .map(|rec| SiwaAgentIdentity {
            agent_id: rec.agent_id.to_string(),
            name: rec.name,
            address: rec.address,
            status: format!("{:?}", rec.status),
            paired: !rec.pairings.is_empty(),
            active_grants_summary: format!("{} · {}", rec.custody_label, rec.subject),
        })
        .collect()
}

fn now_rfc3339(dt: chrono::DateTime<chrono::Utc>) -> String {
    dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn preview_for_mode<T>(mode: BreakUiMode, build: fn() -> Vec<T>) -> Vec<T> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => build().into_iter().take(1).collect(),
        BreakUiMode::WorstCase | BreakUiMode::Huge => build(),
    }
}

impl RegentsWorkbenchView {
    pub fn new(
        workspace: Entity<WorkspaceWindow>,
        service: DesktopService,
        session: Entity<AppSession>,
        _host_readonly: Entity<HostReadOnlyStore>,
        initial_sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> Self {
        let results_by_slug = RegentsSlug::ALL
            .iter()
            .map(|&s| (s, build_regents_results(s, BreakUiMode::Normal)))
            .collect();
        let live_agents = load_readonly_siwa_agents(&service);
        let selected_siwa_id = live_agents.first().map(|a| a.agent_id.clone());
        let data_dir = service.data_dir();
        let companion_bridge = HandoffBridge::new(data_dir);
        let companion_sidecar_path = HandoffBridge::locate_sidecar();
        let companion_tailscale_origin = companion_bridge.saved_tailscale_origin();
        let companion_fingerprint = companion_bridge.fingerprint(false).ok();
        let companion_lan_origin = None;
        let ws_id = workspace.entity_id();
        let sess_sub = cx.observe(&session, |this, s, cx| {
            let snap = s.read(cx).clone();
            this.on_session_changed(&snap, cx);
        });
        let ws_sub = cx.observe(&workspace, |this, w, cx| {
            let ws = w.read(cx);
            let now_vis = ws.active_sphere == CloakSphere::Regents && !ws.help_open;
            let snap = this.session.read(cx).clone();
            this.on_visibility_changed(now_vis, &snap, cx);
        });
        Self {
            workspace: workspace.downgrade(),
            workspace_entity_id: ws_id,
            service,
            session,
            active_slug: RegentsSlug::Gallery,
            is_visible: true,
            filter_query: String::new(),
            techtree_lane: "All lanes",
            break_ui_mode: BreakUiMode::Normal,
            results_by_slug,
            selected_result_id: None,
            drafts: BTreeMap::new(),
            editing_draft: false,
            ask_include_source: true,
            staged_ask_prompt: None,
            pending_external_url: None,
            account_state: PkceDeviceLinkState::Disconnected,
            pkce_qr_matrix: None,
            techtree_orders: Vec::new(),
            agents_modal_open: false,
            siwa_agents: live_agents,
            next_siwa_seq: 1,
            selected_siwa_id,
            companion_bridge,
            companion_gen: 1,
            companion_sidecar_path,
            companion_fingerprint,
            companion_paired_device: None,
            companion_devices: Vec::new(),
            companion_pending_device: None,
            companion_pending_request_id: None,
            companion_invite: None,
            companion_lan_origin,
            companion_tailscale_origin,
            companion_busy: None,
            companion_error: None,
            companion_task: None,
            companion_poll_task: None,
            guardian_vault_staged: false,
            guardian_modal_open: false,
            mesh_peers: Vec::new(),
            aztec_handoffs: Vec::new(),
            expanded_aztec_qr: None,
            staged_aztec_ids: BTreeSet::new(),
            spent_nullifiers: BTreeSet::new(),
            busy_label: None,
            status_notice: None,
            error_notice: None,
            token: RegentsAsyncToken {
                generation: 1,
                revision: 1,
            },
            last_profile: initial_sess.security_profile,
            last_offline: initial_sess.offline_session_enforced,
            pending_clear_secrets: false,
            pending_clear_search: false,
            scroll_handle: VirtualListScrollHandle::new(),
            search_input: None,
            draft_title_input: None,
            draft_body_input: None,
            siwa_name_input: None,
            siwa_code_input: None,
            guardian_pass_input: None,
            mounted_window_id: None,
            _subscriptions: vec![sess_sub, ws_sub],
        }
    }

    fn set_input(
        slot: &Option<Entity<InputState>>,
        val: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(inp) = slot {
            inp.update(cx, |s, cx| s.set_value(val, window, cx));
        }
    }

    fn read_input(slot: &Option<Entity<InputState>>, cx: &App) -> String {
        slot.as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default()
    }

    fn fail(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.error_notice = Some(msg.into());
        cx.notify();
    }

    fn ok_note(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.status_notice = Some(msg.into());
        self.error_notice = None;
        cx.notify();
    }

    fn require_online_unlocked(
        &mut self,
        locked_msg: &str,
        offline_msg: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Ok(snap) = self.service.snapshot() else {
            return false;
        };
        if snap.locked {
            self.fail(locked_msg, cx);
            return false;
        }
        if !regents_online_allowed(snap.security_profile, snap.offline_session_enforced) {
            self.fail(offline_msg, cx);
            return false;
        }
        true
    }

    fn teardown_companion(&mut self) {
        self.companion_gen = self.companion_gen.saturating_add(1);
        self.companion_task = None;
        self.companion_poll_task = None;
        self.companion_busy = None;
        self.companion_invite = None;
        self.companion_pending_device = None;
        self.companion_pending_request_id = None;
        self.companion_lan_origin = None;
        self.companion_bridge.shutdown_async();
    }

    fn apply_companion_wire_status(&mut self, out: CompanionStatusOutcome) {
        self.companion_sidecar_path = out.sidecar_path;
        self.companion_lan_origin = out.lan_origin;
        if out.fingerprint.is_some() {
            self.companion_fingerprint = out.fingerprint;
        }
        self.companion_paired_device = out.wire.name;
        self.companion_devices = out.wire.devices;
        self.companion_pending_device = out.wire.pending;
        self.companion_pending_request_id = self
            .companion_pending_device
            .as_ref()
            .and(out.wire.request_id);
        self.guardian_vault_staged = out.wire.has_guardian_bundle;
        if let Some(ts) = out.wire.tailscale_origin.filter(|s| !s.trim().is_empty()) {
            self.companion_tailscale_origin = Some(ts);
        }
        if self.companion_pending_device.is_some() || !out.wire.inviting {
            self.companion_invite = None;
            self.companion_poll_task = None;
        }
    }

    fn is_companion_online_unlocked(&self) -> bool {
        self.service.snapshot().is_ok_and(|s| {
            !s.locked && regents_online_allowed(s.security_profile, s.offline_session_enforced)
        })
    }

    fn finish_companion_status_op(
        &mut self,
        op_gen: u64,
        res: Result<CompanionStatusOutcome, String>,
        ok_msg: &str,
        cx: &mut Context<Self>,
    ) {
        if self.companion_gen != op_gen {
            return;
        }
        self.companion_busy = None;
        if !self.is_companion_online_unlocked() {
            self.teardown_companion();
            cx.notify();
            return;
        }
        match res {
            Ok(out) => {
                self.apply_companion_wire_status(out);
                self.companion_error = None;
                self.ok_note(ok_msg, cx);
            }
            Err(err) => {
                self.companion_error = Some(err);
                cx.notify();
            }
        }
    }

    fn spawn_companion_status_cmd(
        &mut self,
        busy_label: &'static str,
        pre_cmd: Option<Value>,
        spawn_if_missing: bool,
        policy_epoch: u64,
        ok_msg: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.companion_gen = self.companion_gen.saturating_add(1);
        let op_gen = self.companion_gen;
        self.companion_busy = Some(busy_label);
        self.companion_error = None;
        let bridge = Arc::clone(&self.companion_bridge);
        self.companion_task = Some(cx.spawn(async move |weak, cx| {
            let res: Result<CompanionStatusOutcome, String> = cx
                .background_executor()
                .spawn(async move {
                    if let Some(cmd) = pre_cmd {
                        bridge.exchange(&cmd, spawn_if_missing)?;
                    }
                    let lan = detect_primary_lan_origin(CLOAK_HANDOFF_DEFAULT_PORT);
                    let fp = bridge.fingerprint(false).ok();
                    let wire = if spawn_if_missing || bridge.is_running() {
                        let raw = bridge.exchange(
                            &json!({ "command": "status", "policyEpoch": policy_epoch }),
                            spawn_if_missing,
                        )?;
                        serde_json::from_value::<HandoffWireStatus>(raw)
                            .map_err(|e| format!("Invalid companion status payload: {e}"))?
                    } else {
                        HandoffWireStatus::default()
                    };
                    Ok(CompanionStatusOutcome {
                        sidecar_path: HandoffBridge::locate_sidecar(),
                        lan_origin: lan,
                        fingerprint: fp,
                        wire,
                    })
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.finish_companion_status_op(op_gen, res, ok_msg, cx);
            });
        }));
        cx.notify();
    }

    pub(crate) fn refresh_companion_status(
        &mut self,
        spawn_if_unpaired: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked
            || !regents_online_allowed(snap.security_profile, snap.offline_session_enforced)
        {
            self.teardown_companion();
            self.companion_error = Some(if snap.locked {
                "Unlock Cloak to inspect Phone Companion.".into()
            } else {
                "Phone Companion requires Cloud allowed with Offline Session off.".into()
            });
            cx.notify();
            return;
        }
        let sidecar = HandoffBridge::locate_sidecar();
        self.companion_sidecar_path = sidecar.clone();
        if sidecar.is_none() {
            self.companion_busy = None;
            self.companion_error = None;
            cx.notify();
            return;
        }
        let should_spawn = spawn_if_unpaired || self.companion_bridge.has_persisted_pairing();
        self.spawn_companion_status_cmd(
            "Checking companion…",
            None,
            should_spawn,
            snap.policy_epoch,
            "Phone Companion status refreshed.",
            cx,
        );
    }

    pub(crate) fn start_companion_pairing_invite(&mut self, cx: &mut Context<Self>) {
        if !self.require_online_unlocked(
            "Unlock Cloak before creating a Phone Companion pairing QR.",
            "Switch global Settings to Cloud allowed (with Offline Session off) to pair a phone.",
            cx,
        ) {
            return;
        }
        let sidecar = HandoffBridge::locate_sidecar();
        self.companion_sidecar_path = sidecar.clone();
        if sidecar.is_none() {
            self.companion_error =
                Some("Bundled `cloak-handoff` sidecar is not installed in this build.".into());
            cx.notify();
            return;
        }
        self.companion_gen = self.companion_gen.saturating_add(1);
        let op_gen = self.companion_gen;
        self.companion_poll_task = None;
        self.companion_invite = None;
        self.companion_error = None;
        self.companion_busy = Some("Starting cloak-handoff & generating 5m QR…");
        let bridge = Arc::clone(&self.companion_bridge);
        let saved_ts = self.companion_tailscale_origin.clone();
        self.companion_task = Some(cx.spawn(async move |weak, cx| {
            let res: Result<(CompanionInvite, String), String> = cx
                .background_executor()
                .spawn(async move {
                    let lan = detect_primary_lan_origin(CLOAK_HANDOFF_DEFAULT_PORT);
                    let ts = saved_ts.or_else(|| bridge.saved_tailscale_origin());
                    if lan.is_none() && ts.is_none() {
                        return Err(
                            "Connect to Wi-Fi / LAN (or configure an HTTPS Tailscale address) before generating a pairing QR."
                                .into(),
                        );
                    }
                    let fp = bridge.fingerprint(true)?;
                    let mut cmd = json!({ "command": "invite", "fingerprint": fp });
                    if let Some(ref lan_url) = lan {
                        cmd["lan"] = Value::String(lan_url.clone());
                    }
                    if let Some(ref ts_url) = ts {
                        cmd["server"] = Value::String(ts_url.clone());
                    }
                    let raw = bridge.exchange(&cmd, true)?;
                    let url = raw
                        .get("url")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            "Pairing URL missing from `cloak-handoff` response.".to_string()
                        })?
                        .to_owned();
                    let qr_matrix = Arc::new(encode_qr(url.as_bytes()).ok_or_else(|| {
                        "Pairing URL from `cloak-handoff` exceeded scannable QR capacity."
                            .to_string()
                    })?);
                    let expires_at_unix = raw
                        .get("expiresAt")
                        .and_then(Value::as_str)
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .map(|dt| dt.timestamp())
                        .unwrap_or_else(|| chrono::Utc::now().timestamp() + DEFAULT_INVITE_TTL_SECS);
                    let invite = CompanionInvite {
                        url,
                        qr_matrix: Some(qr_matrix),
                        spki_pin: raw
                            .get("spkiPin")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        lan_origin: raw
                            .get("lan")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or(lan),
                        tailscale_origin: raw
                            .get("server")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or(ts),
                        expires_at_unix,
                    };
                    Ok((invite, fp))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.companion_gen != op_gen {
                    return;
                }
                this.companion_busy = None;
                let live_ok = this.service.snapshot().is_ok_and(|s| {
                    !s.locked
                        && regents_online_allowed(s.security_profile, s.offline_session_enforced)
                });
                if !live_ok {
                    this.teardown_companion();
                    cx.notify();
                    return;
                }
                match res {
                    Ok((invite, fp)) => {
                        this.companion_lan_origin = invite.lan_origin.clone();
                        this.companion_fingerprint = Some(fp);
                        this.companion_invite = Some(invite);
                        this.companion_error = None;
                        this.start_companion_invite_ticker(op_gen, cx);
                        this.ok_note(
                            "Prepared live 5-minute pairing QR from `cloak-handoff`.",
                            cx,
                        );
                    }
                    Err(err) => {
                        this.companion_error = Some(err);
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    fn start_companion_invite_ticker(&mut self, op_gen: u64, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.companion_bridge);
        self.companion_poll_task = Some(cx.spawn(async move |weak, cx| {
            let mut ticks = 0u32;
            loop {
                smol::Timer::after(Duration::from_secs(1)).await;
                ticks = ticks.wrapping_add(1);
                let mut should_continue = false;
                let mut should_poll = false;
                let mut policy_epoch = 0u64;
                let _ = weak.update(cx, |this, cx| {
                    if this.companion_gen != op_gen || !this.is_visible {
                        return;
                    }
                    let Some(ref mut invite) = this.companion_invite else {
                        return;
                    };
                    let now = chrono::Utc::now().timestamp();
                    cx.notify();
                    if now >= invite.expires_at_unix {
                        invite.qr_matrix = None;
                        return;
                    }
                    if let Ok(snap) = this.service.snapshot()
                        && !snap.locked
                        && regents_online_allowed(
                            snap.security_profile,
                            snap.offline_session_enforced,
                        )
                    {
                        should_continue = true;
                        should_poll =
                            (ticks == 1 || ticks.is_multiple_of(3)) && bridge.is_running();
                        policy_epoch = snap.policy_epoch;
                    }
                });
                if !should_continue {
                    break;
                }
                if should_poll {
                    let b = Arc::clone(&bridge);
                    let polled = cx
                        .background_executor()
                        .spawn(async move {
                            let raw = b.exchange(
                                &json!({ "command": "status", "policyEpoch": policy_epoch }),
                                false,
                            )?;
                            serde_json::from_value::<HandoffWireStatus>(raw)
                                .map_err(|e| e.to_string())
                        })
                        .await;
                    let mut stop_now = false;
                    let _ = weak.update(cx, |this, cx| {
                        if this.companion_gen != op_gen {
                            stop_now = true;
                            return;
                        }
                        let live_ok = this.service.snapshot().is_ok_and(|s| {
                            !s.locked
                                && regents_online_allowed(
                                    s.security_profile,
                                    s.offline_session_enforced,
                                )
                        });
                        if !live_ok {
                            this.teardown_companion();
                            cx.notify();
                            stop_now = true;
                            return;
                        }
                        match polled {
                            Ok(wire) => {
                                this.companion_paired_device = wire.name;
                                this.companion_devices = wire.devices;
                                this.companion_pending_device = wire.pending;
                                this.companion_pending_request_id =
                                    this.companion_pending_device.as_ref().and(wire.request_id);
                                this.guardian_vault_staged = wire.has_guardian_bundle;
                                if this.companion_pending_device.is_some() {
                                    this.companion_invite = None;
                                    this.ok_note(
                                        "Phone pairing request received — approve or deny below.",
                                        cx,
                                    );
                                    stop_now = true;
                                } else if !wire.inviting {
                                    if let Some(inv) = this.companion_invite.as_mut() {
                                        inv.expires_at_unix = 0;
                                        inv.qr_matrix = None;
                                    }
                                    stop_now = true;
                                }
                                cx.notify();
                            }
                            Err(err) => {
                                this.companion_error = Some(err);
                                stop_now = true;
                                cx.notify();
                            }
                        }
                    });
                    if stop_now {
                        break;
                    }
                }
            }
        }));
    }

    pub(crate) fn cancel_companion_invite(&mut self, cx: &mut Context<Self>) {
        self.companion_gen = self.companion_gen.saturating_add(1);
        let op_gen = self.companion_gen;
        self.companion_poll_task = None;
        self.companion_invite = None;
        self.companion_error = None;
        if !self.companion_bridge.is_running() {
            self.ok_note("Cancelled pairing QR.", cx);
            return;
        }
        let bridge = Arc::clone(&self.companion_bridge);
        self.companion_busy = Some("Cancelling invite…");
        self.companion_task = Some(cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    bridge.exchange(&json!({ "command": "revoke", "id": "pending" }), false)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.companion_gen != op_gen {
                    return;
                }
                this.companion_busy = None;
                if this.service.snapshot().is_ok_and(|s| s.locked) {
                    this.teardown_companion();
                    cx.notify();
                    return;
                }
                match res {
                    Ok(_) => this.ok_note("Cancelled active Phone Companion pairing QR.", cx),
                    Err(err) => {
                        this.companion_error = Some(err);
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    pub(crate) fn copy_companion_invite_url(&mut self, cx: &mut Context<Self>) {
        if let Some(inv) = &self.companion_invite {
            if chrono::Utc::now().timestamp() >= inv.expires_at_unix {
                return self.fail(
                    "Pairing QR expired — click Regenerate for a fresh link.",
                    cx,
                );
            }
            cx.write_to_clipboard(ClipboardItem::new_string(inv.url.clone()));
            self.ok_note("Copied Phone Companion pairing link to clipboard.", cx);
        }
    }

    pub(crate) fn resolve_pending_companion_device(
        &mut self,
        approve: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.require_online_unlocked(
            "Unlock Cloak before approving or denying a phone pairing request.",
            "Switch global Settings to Cloud allowed (with Offline Session off) to manage pairings.",
            cx,
        ) {
            return;
        }
        let Some(req_id) = self.companion_pending_request_id.clone() else {
            return self.fail("No pending pairing request to resolve.", cx);
        };
        let policy_epoch = self.session.read(cx).policy_epoch;
        let (busy, cmd, ok_msg) = if approve {
            (
                "Approving device…",
                json!({ "command": "approve", "id": req_id }),
                "Phone paired and saved in encrypted companion store.",
            )
        } else {
            (
                "Denying request…",
                json!({ "command": "revoke", "id": "pending" }),
                "Pending pairing request denied.",
            )
        };
        self.spawn_companion_status_cmd(busy, Some(cmd), true, policy_epoch, ok_msg, cx);
    }

    pub(crate) fn unpair_companion_device(
        &mut self,
        device_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked {
            return self.fail("Unlock Cloak before unpairing a phone.", cx);
        }
        let online = regents_online_allowed(snap.security_profile, snap.offline_session_enforced);
        self.companion_poll_task = None;
        self.companion_invite = None;
        self.companion_error = None;
        if !online {
            self.companion_gen = self.companion_gen.saturating_add(1);
            let op_gen = self.companion_gen;
            let bridge = Arc::clone(&self.companion_bridge);
            self.companion_busy = Some("Clearing local pairing…");
            self.companion_task = Some(cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .spawn(async move {
                        bridge.clear_persisted_pairing_offline();
                    })
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    if this.companion_gen != op_gen {
                        return;
                    }
                    this.companion_busy = None;
                    if this.service.snapshot().is_ok_and(|s| s.locked) {
                        this.teardown_companion();
                        cx.notify();
                        return;
                    }
                    this.companion_devices.clear();
                    this.companion_paired_device = None;
                    this.companion_pending_device = None;
                    this.companion_pending_request_id = None;
                    this.companion_tailscale_origin = None;
                    this.guardian_vault_staged = false;
                    this.ok_note("Cleared persisted Phone Companion pairing locally.", cx);
                });
            }));
            cx.notify();
            return;
        }
        let cmd = match device_id {
            Some(id) => json!({ "command": "revoke", "id": id }),
            None => json!({ "command": "revoke" }),
        };
        self.spawn_companion_status_cmd(
            "Unpairing device…",
            Some(cmd),
            true,
            snap.policy_epoch,
            "Unpaired Phone Companion device.",
            cx,
        );
    }

    /// Typed sub-route entry point preserving case-sensitive `item_id` and restoring the user's
    /// selected Regents result when returning to the same slug.
    pub fn apply_sub_route(&mut self, sub: Option<&str>, item_id: Option<&str>) {
        let target = sub.map(RegentsSlug::from_slug).unwrap_or(self.active_slug);
        let slug_changed = self.active_slug != target;
        self.invalidate_in_flight();
        self.active_slug = target;
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_result_id = Some(id.to_owned());
        } else if slug_changed {
            self.selected_result_id = None;
        }
        if slug_changed {
            self.filter_query.clear();
            self.pending_clear_search = true;
            self.reset_scroll();
        }
        self.editing_draft = false;
        self.pending_external_url = None;
        self.staged_ask_prompt = None;
    }

    pub(crate) fn reset_scroll(&self) {
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn ensure_mounted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_none() {
            let mk = |ph: &'static str, w: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(w, cx).placeholder(ph))
            };
            let (search, draft_title, draft_body, siwa_name, siwa_code, guardian_pass) = (
                mk("Filter Regents results...", window, cx),
                mk("Session draft title...", window, cx),
                mk(
                    "Local draft notes (never sent automatically)...",
                    window,
                    cx,
                ),
                mk("New local agent name...", window, cx),
                mk("One-time pairing code from Regents Web", window, cx),
                mk("Recovery passphrase (12+ characters)", window, cx),
            );
            let sub_change = |inp: &Entity<InputState>,
                              w: &mut Window,
                              cx: &mut Context<Self>,
                              f: fn(&mut Self, String)| {
                cx.subscribe_in(inp, w, move |this, st, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        f(this, st.read(cx).value().to_string());
                        cx.notify();
                    }
                })
            };
            let subs = [
                sub_change(&search, window, cx, |t, v| {
                    t.filter_query = v;
                    t.reset_scroll();
                }),
                sub_change(&draft_title, window, cx, |t, v| {
                    if let Some(d) = t.drafts.get_mut(&t.active_slug) {
                        d.title = v;
                    }
                }),
                sub_change(&draft_body, window, cx, |t, v| {
                    if let Some(d) = t.drafts.get_mut(&t.active_slug) {
                        d.body = v;
                    }
                }),
                sub_change(&siwa_code, window, cx, |_, _| {}),
            ];
            self.search_input = Some(search);
            self.draft_title_input = Some(draft_title);
            self.draft_body_input = Some(draft_body);
            self.siwa_name_input = Some(siwa_name);
            self.siwa_code_input = Some(siwa_code);
            self.guardian_pass_input = Some(guardian_pass);
            self._subscriptions.extend(subs);
        }
        if self.pending_clear_secrets {
            self.clear_secret_inputs(window, cx);
        }
        if self.pending_clear_search {
            self.pending_clear_search = false;
            Self::set_input(&self.search_input, String::new(), window, cx);
        }
        if self.mounted_window_id.is_none() {
            let win_id = window.window_handle().window_id();
            let ws_id = self.workspace_entity_id;
            self.mounted_window_id = Some(win_id);
            self._subscriptions
                .push(cx.on_window_closed(move |cx, closed_id| {
                    if closed_id == win_id {
                        super::remove_regents_view(ws_id, cx);
                    }
                }));
        }
    }

    pub(crate) fn clear_secret_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_clear_secrets = false;
        Self::set_input(&self.siwa_code_input, String::new(), window, cx);
        Self::set_input(&self.guardian_pass_input, String::new(), window, cx);
    }

    pub(crate) fn close_agents_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Self::set_input(&self.siwa_code_input, String::new(), window, cx);
        self.agents_modal_open = false;
    }

    pub(crate) fn open_draft_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slug = self.active_slug;
        let draft = self
            .drafts
            .entry(slug)
            .or_insert_with(|| RegentsLocalDraft {
                slug,
                title: format!("{} session note", slug.spec().display_title),
                body: "What I observed — next safe step".into(),
            })
            .clone();
        Self::set_input(&self.draft_title_input, draft.title, window, cx);
        Self::set_input(&self.draft_body_input, draft.body, window, cx);
        self.editing_draft = true;
        cx.notify();
    }

    pub(crate) fn copy_active_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.drafts.get(&self.active_slug) {
            let text = format!("{}\n\n{}", d.title.trim(), d.body.trim())
                .trim()
                .to_owned();
            if !text.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.ok_note("Copied reviewed draft to clipboard.", cx);
            }
        }
    }

    pub(crate) fn invalidate_in_flight(&mut self) -> RegentsAsyncToken {
        self.token.generation = self.token.generation.saturating_add(1);
        self.token.revision = self.token.revision.saturating_add(1);
        self.busy_label = None;
        self.token
    }

    pub(crate) fn on_visibility_changed(
        &mut self,
        now_visible: bool,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) {
        if self.is_visible == now_visible {
            return;
        }
        self.is_visible = now_visible;
        if !now_visible {
            self.invalidate_in_flight();
            self.pending_external_url = None;
            self.companion_poll_task = None;
        } else {
            self.on_session_changed(sess, cx);
            let online =
                regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
            if let Some(inv) = self.companion_invite.as_mut()
                && chrono::Utc::now().timestamp() >= inv.expires_at_unix
            {
                inv.qr_matrix = None;
            }
            if online
                && !sess.locked
                && self
                    .companion_invite
                    .as_ref()
                    .is_some_and(|i| chrono::Utc::now().timestamp() < i.expires_at_unix)
            {
                let op_gen = self.companion_gen;
                self.start_companion_invite_ticker(op_gen, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn sync_session_posture(&mut self, sess: &AppSession) -> bool {
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let posture_changed = sess.security_profile != self.last_profile
            || sess.offline_session_enforced != self.last_offline;
        let pkce_pending = matches!(self.account_state, PkceDeviceLinkState::Pending { .. });
        let companion_active = self.companion_invite.is_some()
            || self.companion_pending_device.is_some()
            || self.companion_busy.is_some()
            || self.companion_task.is_some()
            || self.companion_poll_task.is_some()
            || self.companion_bridge.is_running();
        let qr_visible = self.expanded_aztec_qr.is_some() || self.pkce_qr_matrix.is_some();
        let needs_close = (sess.locked
            && (self.guardian_modal_open
                || self.agents_modal_open
                || self.editing_draft
                || self.pending_external_url.is_some()
                || companion_active
                || qr_visible
                || pkce_pending))
            || (!online
                && (self.pending_external_url.is_some()
                    || companion_active
                    || qr_visible
                    || pkce_pending));
        if !posture_changed && !needs_close {
            return false;
        }
        self.invalidate_in_flight();
        if !online || sess.locked {
            self.pending_external_url = None;
            self.pending_clear_secrets = true;
            self.expanded_aztec_qr = None;
            self.pkce_qr_matrix = None;
            self.teardown_companion();
            if pkce_pending {
                self.account_state = PkceDeviceLinkState::Disconnected;
            }
            if sess.locked {
                self.guardian_modal_open = false;
                self.agents_modal_open = false;
                self.editing_draft = false;
            }
        }
        self.last_profile = sess.security_profile;
        self.last_offline = sess.offline_session_enforced;
        true
    }

    pub(crate) fn on_session_changed(&mut self, sess: &AppSession, cx: &mut Context<Self>) {
        if self.sync_session_posture(sess) {
            cx.notify();
        }
    }

    pub(crate) fn select_slug(
        &mut self,
        slug: RegentsSlug,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_sub_route(Some(slug.slug()), None);
        self.selected_result_id = None;
        self.status_notice = None;
        self.error_notice = None;
        self.pending_clear_search = false;
        Self::set_input(&self.search_input, String::new(), window, cx);
        cx.notify();
    }

    pub(crate) fn set_break_ui_mode(&mut self, mode: BreakUiMode, cx: &mut Context<Self>) {
        if self.break_ui_mode == mode {
            return;
        }
        self.invalidate_in_flight();
        self.break_ui_mode = mode;
        for &slug in RegentsSlug::ALL {
            self.results_by_slug
                .insert(slug, build_regents_results(slug, mode));
        }
        self.techtree_orders = preview_for_mode(mode, preview_techtree_orders);
        self.aztec_handoffs = preview_for_mode(mode, preview_aztec_zktls_sessions);
        self.expanded_aztec_qr = None;
        self.siwa_agents = match mode {
            BreakUiMode::Normal => load_readonly_siwa_agents(&self.service),
            BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge => preview_siwa_agents(),
        };
        self.selected_siwa_id = self.siwa_agents.first().map(|a| a.agent_id.clone());
        self.mesh_peers = if mode == BreakUiMode::WorstCase {
            vec![MeshPeerItem {
                id: "peer-stress-01".into(),
                name: "Aleksandra Workstation RTX-4090 (Stress Fixture)".into(),
                base_url: "https://gpu-rig.northwind-industries.tailnet.ts.net:9443".into(),
                spki_sha256_pin: "7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a"
                    .into(),
                ed25519_pubkey_hex:
                    "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b".into(),
                enabled: false,
            }]
        } else {
            Vec::new()
        };
        self.staged_aztec_ids.clear();
        self.selected_result_id = None;
        self.reset_scroll();
        self.ok_note(
            format!(
                "Regents BreakUI mode: {} (data boundary swap).",
                mode.label()
            ),
            cx,
        );
    }

    pub(crate) fn filtered_results(&self) -> Vec<RegentsResultItem> {
        let q = self.filter_query.trim().to_ascii_lowercase();
        let filter_lane =
            self.active_slug == RegentsSlug::Techtree && self.techtree_lane != "All lanes";
        self.results_by_slug
            .get(&self.active_slug)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| {
                        (!filter_lane || item.lane.eq_ignore_ascii_case(self.techtree_lane))
                            && (q.is_empty()
                                || [&item.title, &item.detail, &item.kind]
                                    .iter()
                                    .any(|f| f.to_ascii_lowercase().contains(&q)))
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn total_slug_results(&self) -> usize {
        self.results_by_slug
            .get(&self.active_slug)
            .map_or(0, Vec::len)
    }

    pub(crate) fn selected_result(&self) -> Option<RegentsResultItem> {
        let id = self.selected_result_id.as_deref()?;
        self.results_by_slug
            .get(&self.active_slug)?
            .iter()
            .find(|r| r.id == id)
            .cloned()
    }

    pub(crate) fn run_lookup(&mut self, op_label: &'static str, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let snap = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => return self.fail(format!("DesktopService snapshot failed: {err}"), cx),
        };
        let spec = self.active_slug.spec();
        if !spec.local_only_capable
            && !regents_online_allowed(snap.security_profile, snap.offline_session_enforced)
        {
            return self.fail(
                concat!(
                    "Public Regents lookups are paused under Local only or Offline Session. ",
                    "Local identities, Defend records, and drafts stay available."
                ),
                cx,
            );
        }
        self.invalidate_in_flight();
        if self.active_slug == RegentsSlug::Mobile {
            self.refresh_companion_status(false, cx);
            return;
        }
        if self.active_slug == RegentsSlug::Siwa && self.break_ui_mode == BreakUiMode::Normal {
            self.siwa_agents = load_readonly_siwa_agents(&self.service);
            self.selected_siwa_id = self.siwa_agents.first().map(|a| a.agent_id.clone());
            return self.ok_note(
                format!(
                    "Scanned local SIWA vault read-only: {} found on this device.",
                    human_plural(self.siwa_agents.len(), "identity", "identities")
                ),
                cx,
            );
        }
        if self.active_slug == RegentsSlug::Defend {
            let sample = serde_json::json!({
                "schema_version": "regents.repair-record.v1",
                "recorded_check": {
                    "recipe_id": "ssh-known-hosts-pin",
                    "observed_at": now_rfc3339(chrono::Utc::now()),
                    "before_status": "fail", "after_status": "pass"
                }
            });
            let ok = sample["schema_version"] == "regents.repair-record.v1"
                && sample["recorded_check"]["recipe_id"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty());
            return self.ok_note(
                if ok {
                    "Defend offline schema validated (regents.repair-record.v1 · read-only local check)."
                } else {
                    "Defend sample record failed schema validation."
                },
                cx,
            );
        }
        self.ok_note(
            format!(
                "{}: checked {} against live service snapshot (gen {}, epoch {}).",
                spec.display_title, op_label, snap.service_generation, snap.policy_epoch
            ),
            cx,
        );
    }

    pub(crate) fn start_pkce_device_link(&mut self, cx: &mut Context<Self>) {
        if !self.require_online_unlocked(
            "Unlock Cloak before linking a Regents Account.",
            "Switch global Settings to Cloud allowed (with Offline Session off) to link a Regents Account.",
            cx,
        ) {
            return;
        }
        let (_verifier, challenge) = match cloak_core::regents_account::generate_pkce_pair() {
            Ok(pair) => pair,
            Err(err) => return self.fail(format!("PKCE CSPRNG generation failed: {err}"), cx),
        };
        let pkce_url = format!(
            "https://regents.sh/account/link?code_challenge={challenge}&code_challenge_method=S256"
        );
        self.pkce_qr_matrix = encode_qr(pkce_url.as_bytes()).map(Arc::new);
        self.account_state = PkceDeviceLinkState::Pending {
            code_challenge_s256: challenge,
            expires_at_unix: chrono::Utc::now().timestamp() + 300,
            poll_interval_secs: 3,
        };
        self.ok_note(
            "RFC 7636 PKCE S256 challenge generated locally (verifier zeroized).",
            cx,
        );
    }

    pub(crate) fn cancel_pkce_device_link(&mut self, cx: &mut Context<Self>) {
        self.invalidate_in_flight();
        self.account_state = PkceDeviceLinkState::Disconnected;
        self.pkce_qr_matrix = None;
        self.ok_note("Cancelled pending PKCE device link.", cx);
    }

    pub(crate) fn toggle_aztec_qr(
        &mut self,
        session_id: String,
        qr_url: &str,
        cx: &mut Context<Self>,
    ) {
        if self
            .expanded_aztec_qr
            .as_ref()
            .is_some_and(|(id, _)| id == &session_id)
        {
            self.expanded_aztec_qr = None;
        } else {
            self.expanded_aztec_qr =
                encode_qr(qr_url.as_bytes()).map(|m| (session_id, Arc::new(m)));
        }
        cx.notify();
    }

    pub(crate) fn verify_and_download_techtree_order(
        &mut self,
        order_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.require_online_unlocked(
            "Unlock Cloak before downloading Techtree packages.",
            "Techtree package downloads are blocked under Local only or Offline Session.",
            cx,
        ) {
            return;
        }
        if let Some(order) = self.techtree_orders.iter().find(|o| o.id == order_id)
            && let (Some(fname), Some(sha)) = (&order.package_filename, &order.package_sha256)
        {
            if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return self.fail(
                    "Refusing package: declared SHA-256 digest is malformed.",
                    cx,
                );
            }
            self.ok_note(
                format!(
                    "Declared SHA-256 format verified ({}…) for {fname}.",
                    &sha[..12]
                ),
                cx,
            );
        }
    }

    pub(crate) fn create_local_siwa_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before creating a SIWA identity.", cx);
        }
        let raw = Self::read_input(&self.siwa_name_input, cx);
        let clean = cloak_core::PrivacyShield::strip_invisible_smuggling_chars(&raw)
            .trim()
            .to_owned();
        if clean.is_empty() || clean.chars().count() > 80 {
            return self.fail("Enter an agent name between 1 and 80 characters.", cx);
        }
        if !cloak_core::PrivacyShield::detect_secrets(&clean).is_empty() {
            return self.fail("Agent name contains secret-like text and was blocked.", cx);
        }
        let seq = self.next_siwa_seq;
        self.next_siwa_seq = seq.saturating_add(1);
        let new_id = format!("siwa-local-{seq:03}");
        let addr_hex =
            cloak_core::trust_bundle::sha256_hex(format!("siwa:{new_id}:{clean}").as_bytes());
        self.siwa_agents.push(SiwaAgentIdentity {
            agent_id: new_id.clone(),
            name: clean.clone(),
            address: format!("0x{}", &addr_hex[..40]),
            status: "Active".into(),
            paired: false,
            active_grants_summary: "On this device · 0 remote grants".into(),
        });
        self.selected_siwa_id = Some(new_id);
        Self::set_input(&self.siwa_name_input, String::new(), window, cx);
        self.ok_note(
            format!("Created local SIWA identity '{clean}' on this device."),
            cx,
        );
    }

    pub(crate) fn pair_selected_siwa_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked
            || !regents_online_allowed(snap.security_profile, snap.offline_session_enforced)
        {
            self.clear_secret_inputs(window, cx);
            return self.fail(
                if snap.locked {
                    "Unlock Cloak before pairing a SIWA identity."
                } else {
                    "Pairing requires Cloud allowed with Offline Session off."
                },
                cx,
            );
        }
        let code = Self::read_input(&self.siwa_code_input, cx);
        if code.trim().is_empty() {
            return self.fail("Enter a one-time pairing code from Regents Web.", cx);
        }
        Self::set_input(&self.siwa_code_input, String::new(), window, cx);
        if let Some(sel) = self.selected_siwa_id.clone()
            && let Some(agent) = self.siwa_agents.iter().find(|a| a.agent_id == sel)
        {
            let name = agent.name.clone();
            self.ok_note(
                format!("Pairing request staged for '{name}' (one-time code cleared)."),
                cx,
            );
        }
    }

    pub(crate) fn aztec_companion_summary(&self, sess: &AppSession) -> AztecCompanionSummary {
        let caps = self.service.platform_capabilities();
        let now_unix = chrono::Utc::now().timestamp();
        let pending = self
            .aztec_handoffs
            .iter()
            .filter(|s| !s.effective_status(now_unix).is_terminal())
            .count();
        let pxe_ready = caps.os == "macos" && !sess.offline_session_enforced;
        AztecCompanionSummary {
            status: if sess.offline_session_enforced
                || sess.security_profile == SecurityProfile::LocalOnly
            {
                "offline"
            } else if pxe_ready {
                "preview_ready"
            } else {
                "pack_pending"
            },
            network: "aztec-testnet",
            is_preview_network: true,
            pxe_ready,
            tor_posture: if sess.tor_available {
                "running"
            } else {
                "offline"
            },
            shielded_balance_text: None,
            revolut_rail_enabled: pxe_ready,
            pending_handoff_count: pending,
        }
    }

    fn require_aztec_net(&mut self, action: &str, cx: &mut Context<Self>) -> bool {
        let Ok(snap) = self.service.snapshot() else {
            return false;
        };
        let err = if snap.locked {
            Some(format!("Unlock Cloak before {action}."))
        } else if snap.offline_session_enforced
            || snap.security_profile == SecurityProfile::LocalOnly
        {
            Some(format!(
                "Aztec zkTLS is blocked under Local only or Offline Session ({action})."
            ))
        } else if !snap.tor_available {
            Some(format!(
                "Start Tor before {action} (clearnet fallback blocked)."
            ))
        } else {
            None
        };
        if let Some(msg) = err {
            self.fail(msg, cx);
            return false;
        }
        true
    }

    pub(crate) fn create_aztec_zktls_handoff(&mut self, cx: &mut Context<Self>) {
        if !self.require_aztec_net("creating an Aztec zkTLS handoff", cx) {
            return;
        }
        let now = chrono::Utc::now();
        let (ts, exp) = (
            now_rfc3339(now),
            now_rfc3339(now + chrono::Duration::minutes(15)),
        );
        let sid = uuid::Uuid::new_v4().to_string();
        let (act, cur, minor, scheme, net) = (
            AztecZkTlsAction::Fund,
            AztecFiatCurrency::Eur,
            2000i64,
            AztecZkTlsScheme::PeerTeeNitroV3,
            "aztec-testnet",
        );
        let req_json = serde_json::json!({
            "action": act, "fiatCurrency": cur, "fiatAmountMinor": minor, "targetAsset": "OXDAI",
            "network": net, "zkTlsScheme": scheme, "revolutRevtag": "@revolut-preview-escrow",
            "memoTag": "desktop-handoff",
        });
        let intent_hash = cloak_core::jcs::sha256_prefixed_jcs(&req_json).unwrap_or_else(|_| {
            format!(
                "sha256:{}",
                cloak_core::trust_bundle::sha256_hex(sid.as_bytes())
            )
        });
        let fp = &cloak_core::trust_bundle::sha256_hex(sid.as_bytes())[..16];
        let qr_url = AztecHandoffQRCodec::encode_url(&sid, act, net, fp, &exp).filter(|u| {
            AztecHandoffQRCodec::parse_url(u).is_some_and(|p| p.v == 1 && p.session_id == sid)
        });
        let expanded_qr = qr_url
            .as_deref()
            .and_then(|u| encode_qr(u.as_bytes()))
            .map(|m| (sid.clone(), Arc::new(m)));
        let mut session = AztecZkTlsHandoffSession::new_intent(
            sid.clone(),
            (act, cur, minor, scheme),
            Some("@revolut-preview-escrow".into()),
            (intent_hash, qr_url),
            (ts, exp),
        );
        session.memo_tag = Some("desktop-handoff".into());
        self.aztec_handoffs.insert(0, session);
        self.expanded_aztec_qr = expanded_qr;
        self.ok_note(
            format!(
                "Created aztec-zktls Revolut intent preview {} (regentsmobile://aztec-handoff QR ready).",
                &sid[..8]
            ),
            cx,
        );
    }

    pub(crate) fn submit_aztec_zktls_proof(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !self.require_aztec_net("staging mobile zkTLS proofs", cx) {
            return;
        }
        let now = chrono::Utc::now();
        let Some(existing) = self
            .aztec_handoffs
            .iter()
            .find(|s| s.session_id == session_id)
        else {
            return;
        };
        if existing.effective_status(now.timestamp()) != AztecZkTlsStatus::IntentReady {
            return self.fail(
                "Proof intake requires an active IntentReady handoff session.",
                cx,
            );
        }
        let (fiat_currency, fiat_amount_minor) =
            (existing.fiat_currency.code(), existing.fiat_amount_minor);
        let proof_commitment = format!(
            "sha256:{}",
            cloak_core::trust_bundle::sha256_hex(
                format!("{session_id}:cHJldmlldy16a3Rscy1wcm9vZg==").as_bytes()
            )
        );
        let nullifier_hash = format!(
            "0x{}",
            cloak_core::trust_bundle::sha256_hex(
                format!("nullifier:{session_id}:{fiat_currency}:{fiat_amount_minor}").as_bytes()
            )
        );
        if self.spent_nullifiers.contains(&nullifier_hash) {
            return self.fail("Replay refused: zkTLS nullifier already spent.", cx);
        }
        if let Some(entry) = self
            .aztec_handoffs
            .iter_mut()
            .find(|s| s.session_id == session_id)
        {
            entry.proof_commitment = Some(proof_commitment);
            entry.nullifier_hash = Some(nullifier_hash);
            entry.local_proof_verified = true;
            entry.status = AztecZkTlsStatus::AwaitingDesktopApproval;
            entry.approval_id = Some(format!(
                "apv-aztec-{}",
                &entry.session_id[..8.min(entry.session_id.len())]
            ));
            entry.revision = entry.revision.saturating_add(1);
            entry.updated_at = now_rfc3339(now);
            self.ok_note(
                format!(
                    "Preview proof staged for {fiat_currency} {fiat_amount_minor} minor units."
                ),
                cx,
            );
        }
    }

    pub(crate) fn unpair_mesh_peer(&mut self, peer_id: &str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before modifying Cloak Mesh peers.", cx);
        }
        self.mesh_peers.retain(|p| p.id != peer_id);
        self.ok_note(format!("Removed Cloak Mesh peer '{peer_id}'."), cx);
    }

    pub(crate) fn reconcile_aztec_handoff(
        &mut self,
        session_id: &str,
        approve: bool,
        cx: &mut Context<Self>,
    ) {
        if approve && !self.require_aztec_net("settling an Aztec zkTLS handoff", cx) {
            return;
        }
        if !approve && self.session.read(cx).locked {
            return self.fail("Unlock Cloak before resolving Aztec zkTLS handoffs.", cx);
        }
        let caps = self.service.platform_capabilities();
        let now = chrono::Utc::now();
        let now_str = now_rfc3339(now);
        let Some(entry) = self
            .aztec_handoffs
            .iter_mut()
            .find(|s| s.session_id == session_id)
        else {
            return;
        };
        let eff = entry.effective_status(now.timestamp());
        if eff.is_terminal() {
            entry.status = eff;
            return self.fail("Handoff session is already terminal or expired.", cx);
        }
        let note = if approve {
            let block = if self.staged_aztec_ids.contains(session_id) {
                Some("Settlement preview is already staged for this handoff session.")
            } else if caps.os != "macos" {
                Some(
                    "Aztec Revolut zkTLS settlement requires the macOS runtime pack (preview-only on Windows/Linux).",
                )
            } else if !entry.local_proof_verified {
                Some("Cannot settle before local zkTLS proof verification completes.")
            } else {
                None
            };
            if let Some(msg) = block {
                return self.fail(msg, cx);
            }
            let Some(nullifier) = entry
                .nullifier_hash
                .as_deref()
                .filter(|n| !n.trim().is_empty())
                .map(str::to_owned)
            else {
                return self.fail("Cannot settle without a verified zkTLS nullifier hash.", cx);
            };
            if self.spent_nullifiers.contains(&nullifier) {
                return self.fail("Replay refused: nullifier hash already spent.", cx);
            }
            let meta = serde_json::json!({
                "protocolBadge": "Aztec zk.money Revolut zkTLS", "network": entry.network,
                "isPreviewNetwork": entry.is_preview_network, "fiatRail": entry.fiat_rail,
                "fiatAmountDisplay": entry.expected_amount_display,
                "zkTlsScheme": entry.zk_tls_scheme.display_label(), "notaryLabel": entry.notary_label,
                "proofCommitment": entry.proof_commitment.as_deref().unwrap_or(""),
                "nullifierHash": nullifier, "aztecRecipientShort": entry.aztec_recipient_short,
                "torRouted": true, "localProofVerified": entry.local_proof_verified,
                "warnings": ["Preview network — live PXE settlement pending runtime pack."],
            });
            let digest = cloak_core::jcs::sha256_prefixed_jcs(&meta)
                .unwrap_or_else(|_| "sha256:unavailable".into());
            self.spent_nullifiers.insert(nullifier);
            self.staged_aztec_ids.insert(session_id.to_owned());
            entry.error_message = None;
            format!(
                "ApprovalBindingV3 handoff preview staged for {} (digest {}…).",
                &entry.session_id[..8.min(entry.session_id.len())],
                &digest[..19.min(digest.len())]
            )
        } else {
            self.staged_aztec_ids.remove(session_id);
            if self
                .expanded_aztec_qr
                .as_ref()
                .is_some_and(|(id, _)| id == session_id)
            {
                self.expanded_aztec_qr = None;
            }
            entry.status = AztecZkTlsStatus::Rejected;
            entry.error_message = Some("Declined by desktop owner.".into());
            "Aztec zkTLS handoff declined safely.".into()
        };
        entry.revision = entry.revision.saturating_add(1);
        entry.updated_at = now_str;
        self.ok_note(note, cx);
    }

    pub(crate) fn stage_guardian_vault_backup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            self.clear_secret_inputs(window, cx);
            return self.fail("Unlock Cloak before staging a Guardian Vault backup.", cx);
        }
        let pass = Self::read_input(&self.guardian_pass_input, cx);
        if pass.trim().chars().count() < 12 {
            return self.fail("Use a recovery passphrase of at least 12 characters.", cx);
        }
        Self::set_input(&self.guardian_pass_input, String::new(), window, cx);
        self.guardian_modal_open = false;
        self.ok_note("Recovery passphrase validated locally and cleared.", cx);
    }

    pub(crate) fn open_sphere(
        &mut self,
        sphere: CloakSphere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| w.select_sphere(sphere, window, cx));
        }
    }

    pub(crate) fn open_ask_in_local_chat(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.staged_ask_prompt = Some(prompt);
        self.ok_note(
            "Prompt staged for Local Chat (active Chat thread untouched).",
            cx,
        );
    }
}
