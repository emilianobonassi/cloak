//! `cloak-handoff` Phone Companion sidecar bridge with strict lock separation:
//! `active_child` is NEVER held across blocking stdio I/O, so policy teardown,
//! timeout watchdogs, and `Drop` terminate the child immediately.

use cloak_core::sidecar_integrity::{locate_installed_sidecar, verify_sidecar_before_spawn};
use cloak_core::storage::{
    ProcessJobObject, SecretStore, read_bounded_regular_file_if_present, reject_symlink_path,
    spawn_managed_child, write_owner_only_atomically,
};
use cloak_desktop_service::domains::workspace_agent::execution_guest::manifest::resolve_non_symlink_path;
use cloak_ui_kit::QrMatrix;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const HANDOFF_KEY_DOMAIN: &[u8] = b"regents-cloak/phone-handoff/key/v1";
const HANDOFF_KEY_FILE: &str = "phone-handoff.key";
const HANDOFF_STORE_FILE: &str = "phone-handoff.sealed";
const HANDOFF_TAILSCALE_FILE: &str = "phone-handoff-tailscale.txt";
const HANDOFF_TLS_KEY: &str = "phone-handoff.sealed.tls.key";
const HANDOFF_TLS_CERT: &str = "phone-handoff.sealed.tls.crt";
const MAX_HANDOFF_LINE_BYTES: usize = 4 * 1024 * 1024;
const HANDOFF_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(15);
const PAUSED_MSG: &str = "Phone Companion paused by privacy policy.";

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
pub(crate) struct HandoffWireStatus {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub pending: Option<String>,
    #[serde(rename = "requestID", default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub devices: Vec<CompanionPairedDevice>,
    #[serde(default)]
    pub inviting: bool,
    #[serde(default)]
    pub has_guardian_bundle: bool,
    #[serde(default)]
    pub tailscale_origin: Option<String>,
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
pub(crate) struct CompanionStatusOutcome {
    pub sidecar_path: Option<PathBuf>,
    pub lan_origin: Option<String>,
    pub fingerprint: Option<String>,
    pub wire: HandoffWireStatus,
}

struct ActiveChild {
    spawn_id: u64,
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
    spawn_id: u64,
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
            ExchangeError::Transport("Phone Companion helper returned invalid JSON.".into())
        })?;
        if let Some(reason) = parsed.get("error").and_then(Value::as_str) {
            return Err(ExchangeError::App(reason.to_owned()));
        }
        Ok(parsed)
    }
}

pub(crate) struct HandoffBridge {
    data_dir: PathBuf,
    active_child: Mutex<Option<ActiveChild>>,
    io: Mutex<Option<HandoffIo>>,
    shutdown_epoch: AtomicU64,
    next_spawn_id: AtomicU64,
}

impl HandoffBridge {
    pub(crate) fn new(data_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            data_dir,
            active_child: Mutex::new(None),
            io: Mutex::new(None),
            shutdown_epoch: AtomicU64::new(1),
            next_spawn_id: AtomicU64::new(1),
        })
    }

    /// Mirrors `cloak_door::locate_handoff_sidecar()` via `cloak_core::sidecar_integrity`.
    /// Searches `Contents/MacOS/cloak-handoff` (macOS), `binaries/cloak-handoff.exe` (Windows),
    /// and `usr/lib/regents-cloak/cloak-handoff` (Linux).
    pub(crate) fn locate_sidecar() -> Option<PathBuf> {
        let bin = if cfg!(windows) {
            "cloak-handoff.exe"
        } else {
            "cloak-handoff"
        };
        let dirs = if cfg!(windows) {
            ["binaries", ""]
        } else {
            ["", "binaries"]
        };
        locate_installed_sidecar(
            "CLOAK_HANDOFF_BIN",
            &[bin],
            &dirs,
            &["", "binaries"],
            &[
                "windows/src-tauri/target/cloud-binaries",
                "guest/handoff/target/release",
                "guest/handoff/target/debug",
                "handoff",
            ],
            false,
        )
        .and_then(|path| resolve_non_symlink_path(&path).ok())
    }

    pub(crate) fn has_persisted_pairing(&self) -> bool {
        self.data_dir.join(HANDOFF_STORE_FILE).is_file()
    }

    pub(crate) fn is_running(&self) -> bool {
        self.active_child.lock().ok().is_some_and(|g| g.is_some())
    }

    pub(crate) fn current_epoch(&self) -> u64 {
        self.shutdown_epoch.load(Ordering::SeqCst)
    }

    fn is_stale(&self, epoch: u64) -> bool {
        self.current_epoch() != epoch
    }

    fn terminate_child_now(&self, spawn_id: u64) {
        let child = self
            .active_child
            .lock()
            .ok()
            .and_then(|mut slot| slot.take_if(|child| child.spawn_id == spawn_id));
        drop(child);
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

    pub(crate) fn saved_tailscale_origin(&self) -> Option<String> {
        let bytes = read_bounded_regular_file_if_present(
            &self.data_dir.join(HANDOFF_TAILSCALE_FILE),
            1024,
            "tailscale-origin",
        )
        .ok()
        .flatten()?;
        let raw = String::from_utf8(bytes).ok()?;
        let trimmed = raw.trim().trim_end_matches('/');
        is_valid_tailscale_origin(trimmed).then(|| trimmed.to_owned())
    }

    fn load_or_create_key(&self, allow_create: bool) -> Result<[u8; 32], String> {
        // Each window owns a separate bridge, but they can share the same key file.
        static KEY_LOCK: Mutex<()> = Mutex::new(());
        let _key_lock = KEY_LOCK
            .lock()
            .map_err(|_| "Companion key storage is unavailable.")?;
        let key_path = self.data_dir.join(HANDOFF_KEY_FILE);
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
        if self.data_dir.join(HANDOFF_STORE_FILE).exists() {
            return Err("Companion pairing store exists but its sealed key is missing — refusing to overwrite.".into());
        }
        if !allow_create {
            return Err("Companion key not initialized yet.".into());
        }
        let mut seed = [0u8; 64];
        for chunk in seed.as_chunks_mut::<16>().0 {
            chunk.copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        }
        let mut key = cloak_core::state::sha256(&seed);
        zeroize_bytes(&mut seed);
        let result = store
            .protect(&key, HANDOFF_KEY_DOMAIN)
            .map_err(|e| format!("Could not seal companion storage key: {e}"))
            .and_then(|sealed| {
                write_owner_only_atomically(&key_path, &sealed)
                    .map_err(|e| format!("Could not save companion storage key: {e}"))
            });
        if let Err(err) = result {
            zeroize_bytes(&mut key);
            return Err(err);
        }
        Ok(key)
    }

    pub(crate) fn fingerprint(&self, allow_create: bool) -> Result<String, String> {
        let mut key = self.load_or_create_key(allow_create)?;
        let mut pre = Vec::with_capacity(29 + key.len());
        pre.extend_from_slice(b"cloak-companion-public-fp-v1:");
        pre.extend_from_slice(&key);
        let hex = cloak_core::trust_bundle::sha256_hex(&pre);
        zeroize_bytes(&mut pre);
        zeroize_bytes(&mut key);
        Ok(hex.chars().take(16).collect())
    }

    fn exchange_io_bounded(
        self: &Arc<Self>,
        io: &mut HandoffIo,
        msg: &Value,
    ) -> Result<Value, ExchangeError> {
        let (done, wait) = mpsc::channel();
        let bridge = Arc::clone(self);
        let spawn_id = io.spawn_id;
        let watchdog = std::thread::Builder::new()
            .name("cloak-gpui-handoff-wd".into())
            .spawn(move || {
                if wait.recv_timeout(HANDOFF_EXCHANGE_TIMEOUT).is_ok() {
                    return false;
                }
                bridge.terminate_child_now(spawn_id);
                true
            })
            .map_err(|err| {
                ExchangeError::Transport(format!("Could not monitor Phone Companion: {err}"))
            })?;
        let result = io.exchange_raw(msg);
        let _ = done.send(());
        if watchdog.join().unwrap_or(true) {
            return Err(ExchangeError::Transport(
                "Phone Companion helper timed out and was stopped.".into(),
            ));
        }
        result
    }

    fn spawn_and_open(self: &Arc<Self>, epoch: u64) -> Result<HandoffIo, String> {
        let binary = Self::locate_sidecar().ok_or_else(|| {
            "Bundled Phone Companion sidecar (`cloak-handoff`) is not installed in this build."
                .to_owned()
        })?;
        let store_path = self.data_dir.join(HANDOFF_STORE_FILE);
        for path in [
            &binary,
            &self.data_dir,
            &store_path,
            &self.data_dir.join(HANDOFF_TLS_KEY),
            &self.data_dir.join(HANDOFF_TLS_CERT),
        ] {
            reject_symlink_path(path)
                .map_err(|e| format!("Cannot use Phone Companion files: {e}"))?;
        }
        #[cfg(not(debug_assertions))]
        {
            use cloak_core::sidecar_integrity::{
                locate_bundled_manifest, verify_sidecar_against_manifest,
            };
            let manifest = locate_bundled_manifest(std::env::current_exe().ok().as_deref())
                .ok_or("Phone Companion requires the bundled app manifest.")?;
            let manifest = resolve_non_symlink_path(&manifest)?;
            verify_sidecar_against_manifest(&binary, &manifest)
                .map_err(|e| format!("Could not verify Phone Companion: {e}"))?;
        }
        verify_sidecar_before_spawn(&binary)
            .map_err(|e| format!("Phone Companion binary integrity check failed: {e}"))?;
        fs::create_dir_all(&self.data_dir)
            .map_err(|e| format!("Could not prepare Phone Companion storage: {e}"))?;
        let mut key = self.load_or_create_key(true)?;
        if self.is_stale(epoch) {
            zeroize_bytes(&mut key);
            return Err(PAUSED_MSG.into());
        }
        let mut cmd = Command::new(&binary);
        cmd.arg(&store_path)
            .arg(host_device_label())
            .env_remove("CLOAK_HANDOFF_INSECURE_HTTP")
            .env_remove("CLOAK_HANDOFF_TLS_CERT")
            .env_remove("CLOAK_HANDOFF_TLS_KEY")
            .env_remove("CLOAK_HANDOFF_BIND")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = spawn_managed_child(cmd).map_err(|e| {
            zeroize_bytes(&mut key);
            format!("Could not start `cloak-handoff`: {e}")
        })?;
        let job = ProcessJobObject::attach_pid(child.id()).ok();
        let abort = |child: &mut Child, key: &mut [u8], msg: &str| {
            zeroize_bytes(key);
            let _ = child.kill();
            let _ = child.wait();
            msg.to_owned()
        };
        let (Some(input), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(abort(
                &mut child,
                &mut key,
                "Phone Companion stdio unavailable.",
            ));
        };
        if let Some(mut stderr) = child.stderr.take() {
            let _ = std::thread::Builder::new()
                .name("cloak-gpui-handoff-stderr".into())
                .spawn(move || {
                    let mut sink = [0u8; 256];
                    while matches!(stderr.read(&mut sink), Ok(n) if n > 0) {}
                });
        }
        let spawn_id = self.next_spawn_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut active) = self.active_child.lock() {
            if self.is_stale(epoch) {
                drop(active);
                return Err(abort(&mut child, &mut key, PAUSED_MSG));
            }
            *active = Some(ActiveChild {
                spawn_id,
                child,
                _job: job,
            });
        } else {
            return Err(abort(
                &mut child,
                &mut key,
                "Phone Companion process lock poisoned.",
            ));
        }
        let mut io = HandoffIo {
            spawn_id,
            input,
            output: BufReader::new(stdout),
        };
        let mut open = json!({ "command": "open" });
        open["key"] = Value::String(encode_base64_standard(&key));
        zeroize_bytes(&mut key);
        let open_res = self.exchange_io_bounded(&mut io, &open);
        if let Value::String(key) = &mut open["key"] {
            zeroize_string(key);
        }
        if let Err(err) = open_res {
            drop(io);
            self.terminate_child_now(spawn_id);
            return Err(match err {
                ExchangeError::App(m) | ExchangeError::Transport(m) => m,
            });
        }
        if self.is_stale(epoch) {
            drop(io);
            self.terminate_child_now(spawn_id);
            return Err(PAUSED_MSG.into());
        }
        Ok(io)
    }

    pub(crate) fn exchange(
        self: &Arc<Self>,
        req: &Value,
        spawn_if_missing: bool,
    ) -> Result<Value, String> {
        self.exchange_at_epoch(self.current_epoch(), req, spawn_if_missing)
    }

    pub(crate) fn exchange_at_epoch(
        self: &Arc<Self>,
        expected_epoch: u64,
        req: &Value,
        spawn_if_missing: bool,
    ) -> Result<Value, String> {
        let mut io_slot = self
            .io
            .lock()
            .map_err(|_| "Phone Companion helper lock poisoned.".to_owned())?;
        if self.is_stale(expected_epoch) {
            // This request may have waited behind a newer connection.
            return Err(PAUSED_MSG.into());
        }
        if io_slot.is_some() && self.child_has_exited() {
            *io_slot = None;
        }
        if io_slot.is_none() {
            if !spawn_if_missing {
                return Err("Phone Companion helper is stopped.".into());
            }
            *io_slot = Some(self.spawn_and_open(expected_epoch)?);
        }
        let io = io_slot
            .as_mut()
            .ok_or_else(|| "Phone Companion helper unavailable.".to_owned())?;
        let spawn_id = io.spawn_id;
        if self.is_stale(expected_epoch) {
            *io_slot = None;
            self.terminate_child_now(spawn_id);
            return Err(PAUSED_MSG.into());
        }
        let res = self.exchange_io_bounded(io, req);
        if self.is_stale(expected_epoch) {
            *io_slot = None;
            self.terminate_child_now(spawn_id);
            return Err(PAUSED_MSG.into());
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
                self.terminate_child_now(spawn_id);
                Err(msg)
            }
        }
    }

    fn detach_child(&self) -> Option<ActiveChild> {
        // Never wait for a blocked exchange. Its stale check will drop its own pipes.
        let io = self.io.try_lock().ok();
        let active = {
            let mut slot = self.active_child.lock().unwrap_or_else(|e| e.into_inner());
            self.shutdown_epoch.fetch_add(1, Ordering::SeqCst);
            slot.take()
        };
        if let Some(mut slot) = io {
            *slot = None;
        }
        active
    }

    pub(crate) fn shutdown_async(self: &Arc<Self>) {
        if let Some(active) = self.detach_child() {
            let _ = std::thread::Builder::new()
                .name("cloak-gpui-handoff-stop".into())
                .spawn(move || drop(active));
        }
    }

    pub(crate) fn shutdown_sync(&self) {
        drop(self.detach_child());
    }

    pub(crate) fn clear_persisted_pairing_offline(&self) {
        let _ = self.clear_persisted_pairing_offline_checked();
    }

    pub(crate) fn clear_persisted_pairing_offline_checked(&self) -> Result<(), String> {
        self.shutdown_sync();
        let mut io = self
            .io
            .lock()
            .map_err(|_| "Phone Companion is unavailable.")?;
        if self.is_running() {
            return Err("Phone Companion restarted. Stop it and try again.".into());
        }
        *io = None;
        reject_symlink_path(&self.data_dir)
            .map_err(|e| format!("Could not open Phone Companion storage: {e}"))?;
        let mut errors = Vec::new();
        for file in [
            HANDOFF_STORE_FILE,
            HANDOFF_TAILSCALE_FILE,
            HANDOFF_TLS_KEY,
            HANDOFF_TLS_CERT,
        ] {
            if let Err(err) = fs::remove_file(self.data_dir.join(file))
                && err.kind() != std::io::ErrorKind::NotFound
            {
                errors.push(format!("{file} ({err})"));
            }
        }
        if !errors.is_empty() {
            return Err(format!(
                "Could not clear all Phone Companion files. Check {}",
                errors.join(", ")
            ));
        }
        Ok(())
    }
}

fn zeroize_bytes(buf: &mut [u8]) {
    for byte in buf {
        // SAFETY: each byte is exclusively borrowed and valid for a byte write.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
}

fn zeroize_string(s: &mut String) {
    let mut bytes = std::mem::take(s).into_bytes();
    zeroize_bytes(&mut bytes);
}

fn encode_base64_standard(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[((n >> 18) & 0x3F) as usize] as char);
        out.push(T[((n >> 12) & 0x3F) as usize] as char);
        out.push(if c.len() > 1 {
            T[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub(crate) fn detect_primary_lan_origin(port: u16) -> Option<String> {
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
        let ip: Ipv4Addr = *addr.ip();
        let [a, b, _, _] = ip.octets();
        let usable = !ip.is_loopback()
            && !ip.is_link_local()
            && !ip.is_unspecified()
            && !ip.is_multicast()
            && (a == 10
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 100 && (64..=127).contains(&b)));
        usable.then(|| format!("https://{ip}:{port}"))
    })
}

fn is_valid_tailscale_origin(raw: &str) -> bool {
    let t = raw.trim();
    let Some(rest) = (!t.is_empty() && t.len() <= 512)
        .then(|| t.strip_prefix("https://"))
        .flatten()
    else {
        return false;
    };
    let auth = rest.trim_end_matches('/');
    if auth.contains(['/', '?', '#', '@']) || auth.contains(char::is_whitespace) {
        return false;
    }
    let host = auth.split(':').next().unwrap_or("").to_ascii_lowercase();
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
