//! Change D: Read-only host projections, single-owner instance lock, deep-link router,
//! tray/menu action model, update policy gate, redacted notifications, and OS RSS probe.
//!
//! Boundary invariant: `inspect_readonly_host_dir` NEVER creates directories, writes files,
//! quarantines host configs, touches keychains, or opens listeners on the inspected host dir.

use chrono::Utc;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::models::{OFFLINE_DATASETS_JSON, scan_installed_models};
use cloak_core::provider_catalog::SignedCatalog;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::state::CloakConfig;
use cloak_core::storage::{make_owner_only_dir, set_owner_only_file_permissions};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

static ACTIVATION_SPOOL_SEQ: AtomicU64 = AtomicU64::new(1);

pub const MAX_DEEP_LINK_BYTES: usize = 2048;
const MAX_ACTIVATION_IPC_BYTES: usize = 8192;
const MAX_PENDING_ACTIVATION_SIGNALS: usize = 512;
const ACTIVATION_SPOOL_BATCH_LIMIT: usize = 64;
const ACTIVATION_IPC_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Error)]
pub enum HostReadOnlyError {
    #[error("invalid deep link: {0}")]
    InvalidDeepLink(String),
    #[error("another Cloak desktop instance is already active (pid {owner_pid:?})")]
    AlreadyRunning { owner_pid: Option<u32> },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInventoryEntry {
    pub id: String,
    pub display_name: String,
    pub role_title: String,
    pub engine: String,
    pub installed: bool,
    pub installed_bytes: u64,
    pub total_bytes: u64,
    pub has_partials: bool,
    pub memory_gib_tenths: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflinePackStatus {
    pub id: String,
    pub name: String,
    pub searchable: bool,
    pub active_level: u8,
    pub installed_files: usize,
    pub total_files: usize,
    pub installed_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSummary {
    pub id: String,
    pub display_name: String,
    pub model_count: usize,
    pub allowed_in_active_profile: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateChannelProjection {
    pub auto_check_enabled: bool,
    pub check_allowed: bool,
    pub requires_tor: bool,
    pub status_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadOnlyHostSnapshot {
    pub host_dir_attached: bool,
    pub config_found: bool,
    pub read_only_enforced: bool,
    pub security_profile: SecurityProfile,
    pub effective_profile: SecurityProfile,
    pub offline_session_enforced: bool,
    pub door_paused: bool,
    pub door_port: u16,
    pub default_model: String,
    pub quick_bar_shortcut: Option<String>,
    pub catalog_revision: String,
    pub provider_count: usize,
    pub catalog_model_count: usize,
    pub providers: Vec<ProviderSummary>,
    pub local_models: Vec<ModelInventoryEntry>,
    pub offline_packs: Vec<OfflinePackStatus>,
    pub update_channel: UpdateChannelProjection,
    pub redacted_diagnostics: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrayMenuAction {
    ShowChat,
    ShowLocal,
    ShowCloud,
    ShowApps,
    ShowPrivateFunds,
    ShowWork,
    ShowRegents,
    ShowSettings,
    TogglePause,
    LockNow,
    CheckUpdates,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayStatusProjection {
    pub profile_label: String,
    pub apps_paused: bool,
    pub locked: bool,
    pub pending_inbox_count: usize,
    pub installed_model_count: usize,
    pub installed_pack_count: usize,
    pub update_check_allowed: bool,
    pub available_actions: Vec<TrayMenuAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationIntent {
    pub id: String,
    pub category: String,
    pub title: String,
    pub body: String,
    pub suppressed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DeepLinkAction {
    OpenSphere {
        sphere: String,
        sub_route: Option<String>,
    },
    OAuthCallbackRedacted {
        provider: String,
    },
}

/// In-memory-only OAuth PKCE callback parameters extracted from a validated callback URL.
///
/// Intentionally does NOT implement `Serialize` or `Deserialize`, and redacts all query
/// values in `fmt::Debug` so OAuth codes and state tokens can never leak into logs,
/// snapshots, diagnostics, or SQLite persistence.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthCallbackParams {
    provider: String,
    code: Option<String>,
    state: Option<String>,
    iss: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

impl OAuthCallbackParams {
    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn state(&self) -> Option<&str> {
        self.state.as_deref()
    }

    pub fn iss(&self) -> Option<&str> {
        self.iss.as_deref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn error_description(&self) -> Option<&str> {
        self.error_description.as_deref()
    }
}

impl fmt::Debug for OAuthCallbackParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthCallbackParams")
            .field("provider", &self.provider)
            .field("code", &self.code.as_ref().map(|_| "[REDACTED]"))
            .field("state", &self.state.as_ref().map(|_| "[REDACTED]"))
            .field("iss", &self.iss.as_ref().map(|_| "[REDACTED]"))
            .field("error", &self.error.as_ref().map(|_| "[REDACTED]"))
            .field(
                "error_description",
                &self.error_description.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessMemorySample {
    pub phys_footprint_mib: Option<f64>,
    pub rss_mib: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivationSignal {
    pub requested_url: Option<String>,
    pub requested_sphere: Option<String>,
    pub timestamp_rfc3339: String,
}

/// Exclusive non-blocking OS single-instance lock + owner-only IPC activation handoff.
pub struct SingleInstanceLock {
    lock_file: File,
    lock_dir: PathBuf,
    pid: u32,
    pending_signals: Arc<Mutex<VecDeque<ActivationSignal>>>,
    failed_spool_files: Mutex<BTreeSet<String>>,
    ipc_started: AtomicBool,
    ipc_shutdown: Arc<tokio::sync::Notify>,
    bound_socket_path: Mutex<Option<PathBuf>>,
}

impl SingleInstanceLock {
    pub fn acquire(lock_dir: &Path) -> Result<Self, HostReadOnlyError> {
        make_owner_only_dir(lock_dir)?;
        let path = lock_dir.join("cloak-desktop.instance.lock");
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)?;
        if file.try_lock().is_err() {
            let mut raw = String::new();
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.read_to_string(&mut raw);
            let owner_pid = raw.trim().parse::<u32>().ok();
            return Err(HostReadOnlyError::AlreadyRunning { owner_pid });
        }
        let _ = set_owner_only_file_permissions(&path);
        let pid = std::process::id();
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        writeln!(file, "{pid}")?;
        file.flush()?;
        #[cfg(unix)]
        activation_ipc::remove_stale_socket_if_present(lock_dir);
        Ok(Self {
            lock_file: file,
            lock_dir: lock_dir.to_path_buf(),
            pid,
            pending_signals: Arc::new(Mutex::new(VecDeque::new())),
            failed_spool_files: Mutex::new(BTreeSet::new()),
            ipc_started: AtomicBool::new(false),
            ipc_shutdown: Arc::new(tokio::sync::Notify::new()),
            bound_socket_path: Mutex::new(None),
        })
    }

    pub fn owner_pid(&self) -> u32 {
        self.pid
    }

    pub fn lock_dir(&self) -> &Path {
        &self.lock_dir
    }

    /// Starts ONE event-driven, owner-only IPC activation listener bound synchronously before
    /// returning (zero idle polling). Idempotent across repeated calls / multiple windows.
    pub fn start_ipc_listener(
        &self,
        handle: &tokio::runtime::Handle,
        on_signal: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), HostReadOnlyError> {
        if self.ipc_started.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        // Drain any signals spooled before the IPC listener came online into our FIFO queue.
        let preloaded = self.drain_spool_batch_into_queue(ACTIVATION_SPOOL_BATCH_LIMIT);
        let res = activation_ipc::start_listener(
            &self.lock_dir,
            handle,
            Arc::clone(&self.pending_signals),
            Arc::clone(&self.ipc_shutdown),
            Arc::clone(&on_signal),
        );
        match res {
            Ok(bound_path) => {
                if let Ok(mut slot) = self.bound_socket_path.lock() {
                    *slot = bound_path;
                }
                if preloaded > 0 {
                    on_signal();
                }
                Ok(())
            }
            Err(err) => {
                self.ipc_started.store(false, Ordering::Release);
                Err(HostReadOnlyError::Io(err))
            }
        }
    }

    /// Returns true if any activation signal is queued in memory or in a readable spool file.
    pub fn has_pending_activation_signals(&self) -> bool {
        if self.pending_signals.lock().is_ok_and(|q| !q.is_empty()) {
            return true;
        }
        let failed = self
            .failed_spool_files
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let Ok(rd) = fs::read_dir(&self.lock_dir) else {
            return false;
        };
        rd.flatten().any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| is_activation_spool_file(name) && !failed.contains(name))
        })
    }

    /// Drains up to `max_items` activation spool files in a single directory scan into the
    /// in-memory FIFO queue. NEVER queues a signal unless the spool file was genuinely removed;
    /// any file that fails removal or read is quarantined once in `failed_spool_files` so an
    /// unremovable file can never spin or loop the UI thread.
    fn drain_spool_batch_into_queue(&self, max_items: usize) -> usize {
        let Ok(rd) = fs::read_dir(&self.lock_dir) else {
            return 0;
        };
        let failed_snapshot = self
            .failed_spool_files
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let mut files: Vec<(String, PathBuf)> = rd
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                (is_activation_spool_file(&name) && !failed_snapshot.contains(&name))
                    .then(|| (name, entry.path()))
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));

        let mut added = 0usize;
        for (name, path) in files.into_iter().take(max_items) {
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => {
                    if let Ok(mut failed) = self.failed_spool_files.lock() {
                        failed.insert(name);
                    }
                    continue;
                }
            };
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => {
                    if let Ok(mut failed) = self.failed_spool_files.lock() {
                        failed.insert(name);
                    }
                    continue;
                }
            }
            if let Ok(sig) = serde_json::from_slice::<ActivationSignal>(&bytes)
                && let Ok(mut q) = self.pending_signals.lock()
                && q.len() < MAX_PENDING_ACTIVATION_SIGNALS
            {
                q.push_back(sig);
                added += 1;
            }
        }
        added
    }

    /// Consumes the oldest pending activation signal strictly once in FIFO order.
    pub fn take_activation_signal(&self) -> Option<ActivationSignal> {
        if let Ok(mut q) = self.pending_signals.lock()
            && let Some(sig) = q.pop_front()
        {
            return Some(sig);
        }
        if self.drain_spool_batch_into_queue(ACTIVATION_SPOOL_BATCH_LIMIT) == 0 {
            return None;
        }
        self.pending_signals
            .lock()
            .ok()
            .and_then(|mut q| q.pop_front())
    }

    /// Sends an activation handoff signal to the owning instance over the owner-only IPC channel,
    /// falling back to an atomic sequenced FIFO spool file ONLY when no IPC listener is bound yet
    /// (for example standalone lock tests or early startup before listener bind).
    pub fn post_activation_signal(
        lock_dir: &Path,
        requested_url: Option<String>,
        requested_sphere: Option<String>,
    ) -> Result<(), HostReadOnlyError> {
        let sig = ActivationSignal {
            requested_url,
            requested_sphere,
            timestamp_rfc3339: Utc::now().to_rfc3339(),
        };
        match activation_ipc::try_send(lock_dir, &sig) {
            Ok(true) => Ok(()),
            Ok(false) => write_activation_spool_file(lock_dir, &sig),
            Err(err) => Err(HostReadOnlyError::Io(err)),
        }
    }
}

fn write_activation_spool_file(
    lock_dir: &Path,
    sig: &ActivationSignal,
) -> Result<(), HostReadOnlyError> {
    make_owner_only_dir(lock_dir)?;
    let bytes = serde_json::to_vec_pretty(sig)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let ts_nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0u128, |d| d.as_nanos());
    let seq = ACTIVATION_SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let final_name = format!("activate-{ts_nanos:020}-{seq:08}-{pid:08}.json");
    let tmp_name = format!(".activate-tmp-{pid}-{seq}-{ts_nanos}.json");
    let tmp_path = lock_dir.join(tmp_name);
    let final_path = lock_dir.join(final_name);
    if let Err(err) = fs::write(&tmp_path, &bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(HostReadOnlyError::Io(err));
    }
    let _ = set_owner_only_file_permissions(&tmp_path);
    if let Err(err) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(HostReadOnlyError::Io(err));
    }
    Ok(())
}

fn is_activation_spool_file(name: &str) -> bool {
    name == "cloak-desktop.activate.json"
        || (name.starts_with("activate-") && name.ends_with(".json"))
}

impl Drop for SingleInstanceLock {
    fn drop(&mut self) {
        self.ipc_shutdown.notify_waiters();
        if let Ok(mut slot) = self.bound_socket_path.lock()
            && let Some(path) = slot.take()
        {
            let _ = fs::remove_file(path);
        }
        let _ = self.lock_file.unlock();
    }
}

async fn serve_activation_connection<S>(
    stream: S,
    pending_signals: Arc<Mutex<VecDeque<ActivationSignal>>>,
    on_signal: Arc<dyn Fn() + Send + Sync>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half.take(MAX_ACTIVATION_IPC_BYTES as u64));
    let mut line = String::new();
    let read_res = tokio::time::timeout(ACTIVATION_IPC_TIMEOUT, reader.read_line(&mut line)).await;
    let reply: &[u8] = match read_res {
        Ok(Ok(n)) if n > 0 && line.ends_with('\n') => {
            match serde_json::from_str::<ActivationSignal>(line.trim()) {
                Ok(sig) => {
                    let pushed = pending_signals.lock().is_ok_and(|mut q| {
                        if q.len() < MAX_PENDING_ACTIVATION_SIGNALS {
                            q.push_back(sig);
                            true
                        } else {
                            false
                        }
                    });
                    if pushed {
                        on_signal();
                        b"OK\n"
                    } else {
                        b"BUSY\n"
                    }
                }
                Err(_) => b"ERR\n",
            }
        }
        _ => b"ERR\n",
    };
    let _ = tokio::time::timeout(ACTIVATION_IPC_TIMEOUT, write_half.write_all(reply)).await;
    let _ = tokio::time::timeout(ACTIVATION_IPC_TIMEOUT, write_half.flush()).await;
}

fn dir_fingerprint16(dir: &Path) -> String {
    let canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let digest = Sha256::digest(canon.to_string_lossy().as_bytes());
    hex::encode(&digest[..8])
}

#[cfg(unix)]
mod activation_ipc {
    use super::{
        ACTIVATION_IPC_TIMEOUT, ActivationSignal, dir_fingerprint16, serve_activation_connection,
    };
    use cloak_core::storage::make_owner_only_dir;
    use std::collections::VecDeque;
    use std::fs;
    use std::io::{self, BufRead, BufReader, Write};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener as StdUnixListener, UnixStream as StdUnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use tokio::net::UnixListener;

    fn current_euid() -> u32 {
        unsafe { libc::geteuid() }
    }

    pub(super) fn socket_path(lock_dir: &Path) -> PathBuf {
        let canon = fs::canonicalize(lock_dir).unwrap_or_else(|_| lock_dir.to_path_buf());
        let direct = canon.join("activate.sock");
        // Keep `sun_path` safely below macOS's 104-byte `sockaddr_un` limit including `.tmp.<pid>`.
        if direct.as_os_str().len() <= 76 {
            return direct;
        }
        let dir = std::env::temp_dir().join(format!("cloak-act-{}", current_euid()));
        dir.join(format!("a-{}.sock", dir_fingerprint16(&canon)))
    }

    pub(super) fn remove_stale_socket_if_present(lock_dir: &Path) {
        let path = socket_path(lock_dir);
        if let Ok(meta) = fs::symlink_metadata(&path)
            && !meta.file_type().is_symlink()
            && meta.uid() == current_euid()
        {
            let _ = fs::remove_file(&path);
        }
    }

    fn verify_peer_uid(stream: &StdUnixStream, expected_uid: u32) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let mut cred = libc::ucred {
                pid: 0,
                uid: u32::MAX,
                gid: u32::MAX,
            };
            let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            let rc = unsafe {
                libc::getsockopt(
                    stream.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_PEERCRED,
                    (&mut cred as *mut libc::ucred).cast(),
                    &mut len,
                )
            };
            if rc != 0 {
                return Err(io::Error::last_os_error());
            }
            if cred.uid != expected_uid {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "activation socket answered by another user account",
                ));
            }
            Ok(())
        }
        #[cfg(any(
            target_os = "macos",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "ios"
        ))]
        {
            let mut uid: libc::uid_t = u32::MAX;
            let mut gid: libc::gid_t = u32::MAX;
            let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
            if rc != 0 {
                return Err(io::Error::last_os_error());
            }
            if uid != expected_uid {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "activation socket answered by another user account",
                ));
            }
            Ok(())
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "ios"
        )))]
        {
            let _ = (stream, expected_uid);
            Ok(())
        }
    }

    /// Returns `Ok(true)` if delivered over IPC, `Ok(false)` if no IPC listener socket exists yet.
    pub(super) fn try_send(lock_dir: &Path, sig: &ActivationSignal) -> io::Result<bool> {
        let path = socket_path(lock_dir);
        let expected_uid = current_euid();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        };
        if meta.file_type().is_symlink() || meta.uid() != expected_uid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "activation socket is not owned by this account",
            ));
        }
        let mut stream = StdUnixStream::connect(&path)?;
        stream.set_read_timeout(Some(ACTIVATION_IPC_TIMEOUT))?;
        stream.set_write_timeout(Some(ACTIVATION_IPC_TIMEOUT))?;
        verify_peer_uid(&stream, expected_uid)?;
        let mut payload =
            serde_json::to_vec(sig).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        payload.push(b'\n');
        stream.write_all(&payload)?;
        stream.flush()?;
        let mut ack = String::new();
        let mut reader = BufReader::new(stream);
        reader.read_line(&mut ack)?;
        if ack.trim() == "OK" {
            Ok(true)
        } else {
            Err(io::Error::other(format!(
                "activation handoff rejected by running instance: {}",
                ack.trim()
            )))
        }
    }

    pub(super) fn start_listener(
        lock_dir: &Path,
        handle: &tokio::runtime::Handle,
        pending_signals: Arc<Mutex<VecDeque<ActivationSignal>>>,
        shutdown: Arc<tokio::sync::Notify>,
        on_signal: Arc<dyn Fn() + Send + Sync>,
    ) -> io::Result<Option<PathBuf>> {
        let expected_uid = current_euid();
        let path = socket_path(lock_dir);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            make_owner_only_dir(parent)?;
        }
        if fs::symlink_metadata(&path).is_ok() {
            let _ = fs::remove_file(&path);
        }
        let tmp = path.with_extension(format!("sock.tmp.{}", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let std_listener = StdUnixListener::bind(&tmp)?;
        if let Err(err) = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
            .and_then(|()| fs::rename(&tmp, &path))
        {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        std_listener.set_nonblocking(true)?;
        let _enter = handle.enter();
        let listener = UnixListener::from_std(std_listener)?;
        handle.spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown.notified() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else {
                            continue;
                        };
                        if stream.peer_cred().is_ok_and(|c| c.uid() == expected_uid) {
                            tokio::spawn(serve_activation_connection(
                                stream,
                                Arc::clone(&pending_signals),
                                Arc::clone(&on_signal),
                            ));
                        }
                    }
                }
            }
        });
        Ok(Some(path))
    }
}

#[cfg(windows)]
mod activation_ipc {
    use super::{ActivationSignal, dir_fingerprint16, serve_activation_connection};
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::io::{self, BufRead, BufReader, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::{Arc, Mutex};
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidA, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        EqualSid, GetTokenInformation, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
        TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    struct ProcessUser(Vec<usize>);
    impl ProcessUser {
        fn sid(&self) -> PSID {
            unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
        }
    }

    fn process_user(process: HANDLE) -> io::Result<ProcessUser> {
        unsafe {
            let mut token: HANDLE = ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let _guard = HandleGuard(token);
            let mut needed: u32 = 0;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
            if needed == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
            if GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(ProcessUser(buf))
        }
    }

    fn current_user_sid_string() -> io::Result<String> {
        let user = process_user(unsafe { GetCurrentProcess() })?;
        unsafe {
            let mut text = ptr::null_mut();
            if ConvertSidToStringSidA(user.sid(), &mut text) == 0 {
                return Err(io::Error::last_os_error());
            }
            let sid = std::ffi::CStr::from_ptr(text.cast())
                .to_string_lossy()
                .into_owned();
            LocalFree(text.cast());
            Ok(sid)
        }
    }

    fn runs_as_this_account(pid: u32) -> io::Result<bool> {
        let this = process_user(unsafe { GetCurrentProcess() })?;
        let proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if proc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _guard = HandleGuard(proc);
        Ok(unsafe { EqualSid(this.sid(), process_user(proc)?.sid()) } != 0)
    }

    fn pipe_name(lock_dir: &Path, sid: &str) -> String {
        format!(
            r"\\.\pipe\sh.regents.cloak.desktop.activate.{sid}.{}",
            dir_fingerprint16(lock_dir)
        )
    }

    struct OwnerOnly(PSECURITY_DESCRIPTOR);
    impl OwnerOnly {
        fn new(sid: &str) -> io::Result<Self> {
            let text: Vec<u16> = format!("D:P(A;;GA;;;{sid})")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
            let made = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    text.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    ptr::null_mut(),
                )
            };
            if made == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(descriptor))
        }
    }
    impl Drop for OwnerOnly {
        fn drop(&mut self) {
            unsafe { LocalFree(self.0) };
        }
    }

    fn create_pipe(name: &str, sid: &str, first: bool) -> io::Result<NamedPipeServer> {
        let descriptor = OwnerOnly::new(sid)?;
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    name,
                    (&mut attrs as *mut SECURITY_ATTRIBUTES).cast::<c_void>(),
                )
        }
    }

    pub(super) fn try_send(lock_dir: &Path, sig: &ActivationSignal) -> io::Result<bool> {
        let sid = current_user_sid_string()?;
        let name = pipe_name(lock_dir, &sid);
        let mut pipe = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(&name)
        {
            Ok(p) => p,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        };
        let mut server_pid = 0u32;
        if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut server_pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if !runs_as_this_account(server_pid)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "activation pipe answered by another user account",
            ));
        }
        let mut payload =
            serde_json::to_vec(sig).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        payload.push(b'\n');
        pipe.write_all(&payload)?;
        pipe.flush()?;
        let mut ack = String::new();
        let mut reader = BufReader::new(pipe);
        reader.read_line(&mut ack)?;
        if ack.trim() == "OK" {
            Ok(true)
        } else {
            Err(io::Error::other(format!(
                "activation handoff rejected by running instance: {}",
                ack.trim()
            )))
        }
    }

    pub(super) fn start_listener(
        lock_dir: &Path,
        handle: &tokio::runtime::Handle,
        pending_signals: Arc<Mutex<VecDeque<ActivationSignal>>>,
        shutdown: Arc<tokio::sync::Notify>,
        on_signal: Arc<dyn Fn() + Send + Sync>,
    ) -> io::Result<Option<PathBuf>> {
        let sid = current_user_sid_string()?;
        let name = pipe_name(lock_dir, &sid);
        let _enter = handle.enter();
        let mut waiting = create_pipe(&name, &sid, true)?;
        handle.spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown.notified() => break,
                    connected = waiting.connect() => {
                        let Ok(next) = create_pipe(&name, &sid, false) else {
                            break;
                        };
                        let instance = std::mem::replace(&mut waiting, next);
                        if connected.is_ok() {
                            tokio::spawn(serve_activation_connection(
                                instance,
                                Arc::clone(&pending_signals),
                                Arc::clone(&on_signal),
                            ));
                        }
                    }
                }
            }
        });
        Ok(None)
    }
}

#[cfg(not(any(unix, windows)))]
mod activation_ipc {
    use super::ActivationSignal;
    use std::collections::VecDeque;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    pub(super) fn try_send(_lock_dir: &Path, _sig: &ActivationSignal) -> io::Result<bool> {
        Ok(false)
    }

    pub(super) fn start_listener(
        _lock_dir: &Path,
        _handle: &tokio::runtime::Handle,
        _pending_signals: Arc<Mutex<VecDeque<ActivationSignal>>>,
        _shutdown: Arc<tokio::sync::Notify>,
        _on_signal: Arc<dyn Fn() + Send + Sync>,
    ) -> io::Result<Option<PathBuf>> {
        Ok(None)
    }
}

/// Strictly validates and parses `cloak://` and `cloak-dev://` deep links without echoing secrets.
///
/// Any OAuth PKCE query parameters are dropped before returning `DeepLinkAction`.
/// Call [`parse_deep_link_with_oauth_params`] when the caller needs the in-memory-only
/// [`OAuthCallbackParams`] for live PKCE exchange (Orbio, Monerium, OpenRouter).
pub fn parse_deep_link_url(raw: &str) -> Result<DeepLinkAction, HostReadOnlyError> {
    parse_deep_link_with_oauth_params(raw).map(|(action, _)| action)
}

/// Validates and parses a `cloak://` or `cloak-dev://` deep link, returning both the
/// strictly redacted [`DeepLinkAction`] (safe for UI/audit logs) and optional in-memory-only
/// [`OAuthCallbackParams`] for PKCE callbacks.
pub fn parse_deep_link_with_oauth_params(
    raw: &str,
) -> Result<(DeepLinkAction, Option<OAuthCallbackParams>), HostReadOnlyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DEEP_LINK_BYTES {
        return Err(HostReadOnlyError::InvalidDeepLink(
            "empty or oversized deep link URL".into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) || trimmed.contains("..") {
        return Err(HostReadOnlyError::InvalidDeepLink(
            "disallowed characters in deep link URL".into(),
        ));
    }
    let rest = trimmed
        .strip_prefix("cloak://")
        .or_else(|| trimmed.strip_prefix("cloak-dev://"))
        .ok_or_else(|| {
            HostReadOnlyError::InvalidDeepLink(
                "only cloak:// and cloak-dev:// schemes are accepted".into(),
            )
        })?;
    let without_fragment = rest.split('#').next().unwrap_or("");
    let (route_only, query_opt) = match without_fragment.split_once('?') {
        Some((route, q)) => (route, Some(q)),
        None => (without_fragment, None),
    };
    let cleaned = route_only.trim_matches('/');
    let mut parts = cleaned.split('/');
    let host = parts.next().unwrap_or("").to_ascii_lowercase();
    let tail: Vec<String> = parts
        .filter(|p| !p.is_empty())
        .map(|p| p.to_ascii_lowercase())
        .collect();

    match host.as_str() {
        "" | "chat" => Ok((
            DeepLinkAction::OpenSphere {
                sphere: "chat".into(),
                sub_route: None,
            },
            None,
        )),
        "local" | "local-models" | "library" | "profile" | "offline" => {
            let sub = if host == "local" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "local".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "cloud" | "credits" | "zkapi" | "malibu" => {
            let sub = if host == "cloud" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "cloud".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "apps" | "agent-home" | "proposals" | "activity" | "permissions" => {
            let sub = if host == "apps" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "apps".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "private-funds" | "privatefunds" | "shieldedwallet" | "private" => Ok((
            DeepLinkAction::OpenSphere {
                sphere: "privateFunds".into(),
                sub_route: tail.first().cloned(),
            },
            None,
        )),
        "work" | "local-work" | "taskmarket" | "arkhai" | "antseed" | "darkbloom" | "yukon"
        | "pearl" | "poidh" | "imd" => {
            let sub = if host == "work" || host == "local-work" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "work".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "regents" => Ok((
            DeepLinkAction::OpenSphere {
                sphere: "regents".into(),
                sub_route: tail.first().cloned(),
            },
            None,
        )),
        "settings" | "updates" | "status" => {
            let sub = if host == "settings" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "settings".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "oauth"
            if tail.len() >= 2
                && matches!(tail[0].as_str(), "orbio" | "monerium" | "openrouter")
                && tail[1] == "callback" =>
        {
            let provider = tail[0].clone();
            let params = parse_oauth_query_params(&provider, query_opt.unwrap_or(""));
            Ok((
                DeepLinkAction::OAuthCallbackRedacted { provider },
                Some(params),
            ))
        }
        other => Err(HostReadOnlyError::InvalidDeepLink(format!(
            "unsupported route '{other}'"
        ))),
    }
}

fn record_unique_param(slot: &mut Option<String>, seen: &mut bool, val: String) {
    if *seen {
        *slot = None;
    } else {
        *seen = true;
        if !val.is_empty() {
            *slot = Some(val);
        }
    }
}

fn parse_oauth_query_params(provider: &str, query: &str) -> OAuthCallbackParams {
    let mut code = None;
    let mut code_seen = false;
    let mut state = None;
    let mut state_seen = false;
    let mut iss = None;
    let mut iss_seen = false;
    let mut error = None;
    let mut error_description = None;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (raw_k, raw_v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        let key = percent_decode_query(raw_k).to_ascii_lowercase();
        let val = percent_decode_query(raw_v);
        match key.as_str() {
            "code" => record_unique_param(&mut code, &mut code_seen, val),
            "state" => record_unique_param(&mut state, &mut state_seen, val),
            "iss" => record_unique_param(&mut iss, &mut iss_seen, val),
            "error" if !val.is_empty() && error.is_none() => error = Some(val),
            "error_description" if !val.is_empty() && error_description.is_none() => {
                error_description = Some(val);
            }
            _ => {}
        }
    }
    OAuthCallbackParams {
        provider: provider.to_owned(),
        code,
        state,
        iss,
        error,
        error_description,
    }
}

fn percent_decode_query(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Evaluates update policy strictly according to `SecurityProfile` and `offline_session_enforced`.
///
/// Matches `0.11.4` `require_clearnet_session` 1:1: signed update checks use direct clearnet
/// connections and are paused under Offline Session, `LocalOnly`, AND `AnonCloud`.
pub fn evaluate_update_channel(
    profile: SecurityProfile,
    offline_session_enforced: bool,
    auto_check_enabled: bool,
) -> UpdateChannelProjection {
    if offline_session_enforced {
        return UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: false,
            requires_tor: false,
            status_summary: "Signed update checks are paused while Offline Session is enabled."
                .into(),
        };
    }
    match profile {
        SecurityProfile::LocalOnly => UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: false,
            requires_tor: false,
            status_summary: "Signed update checks are paused under Local only.".into(),
        },
        SecurityProfile::AnonCloud => UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: false,
            requires_tor: false,
            status_summary:
                "Signed update checks use direct clearnet connections and are paused under Anonymous cloud."
                    .into(),
        },
        SecurityProfile::PrivateCloud => UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: true,
            requires_tor: false,
            status_summary: if auto_check_enabled {
                "Signed update checks enabled (automatic).".into()
            } else {
                "Signed update checks allowed on request.".into()
            },
        },
    }
}

/// Inspects an existing Cloak host data directory strictly READ-ONLY.
/// Writes ZERO bytes, creates ZERO files or directories, and opens NO network sockets.
pub fn inspect_readonly_host_dir(host_dir: Option<&Path>) -> ReadOnlyHostSnapshot {
    let mut diagnostics = Vec::new();
    let (config, config_found) = match host_dir {
        Some(dir) => {
            let cfg_path = dir.join("config.json");
            match fs::read(&cfg_path) {
                Ok(bytes) => match serde_json::from_slice::<CloakConfig>(&bytes) {
                    Ok(cfg) => {
                        diagnostics.push(redact_diagnostic_text(&format!(
                            "Loaded read-only host config from {}",
                            cfg_path.display()
                        )));
                        (cfg, true)
                    }
                    Err(err) => {
                        diagnostics.push(redact_diagnostic_text(&format!(
                            "Host config unreadable (left untouched): {err}"
                        )));
                        (CloakConfig::default(), false)
                    }
                },
                Err(_) => {
                    diagnostics.push(redact_diagnostic_text(&format!(
                        "No config.json found in {} (using safe defaults; read-only).",
                        dir.display()
                    )));
                    (CloakConfig::default(), false)
                }
            }
        }
        None => {
            diagnostics
                .push("No external host directory attached; showing bundled catalogs.".into());
            (CloakConfig::default(), false)
        }
    };

    let security_profile = config.firewall_snapshot.security_profile;
    let effective_profile = if config.offline_session_enforced {
        SecurityProfile::LocalOnly
    } else {
        security_profile
    };

    // Bundled Ed25519-reviewed provider catalog (strictly offline, zero network calls).
    let catalog = SignedCatalog::bundled();
    let mut model_counts_by_provider: BTreeMap<&str, usize> = BTreeMap::new();
    for m in &catalog.models {
        *model_counts_by_provider
            .entry(m.provider_id.as_str())
            .or_insert(0) += 1;
    }
    let providers: Vec<ProviderSummary> = catalog
        .providers
        .iter()
        .map(|p| {
            let allowed = match effective_profile {
                SecurityProfile::LocalOnly => p.id.eq_ignore_ascii_case("local"),
                SecurityProfile::AnonCloud => {
                    p.id.eq_ignore_ascii_case("local") || p.id.eq_ignore_ascii_case("zkapi")
                }
                SecurityProfile::PrivateCloud => true,
            };
            ProviderSummary {
                id: p.id.clone(),
                display_name: p.display_name.clone(),
                model_count: model_counts_by_provider
                    .get(p.id.as_str())
                    .copied()
                    .unwrap_or(0),
                allowed_in_active_profile: allowed,
            }
        })
        .collect();

    // Local model scan (strictly read-only metadata check on `<host_dir>/models`).
    let models_dir = host_dir
        .map(|d| d.join("models"))
        .unwrap_or_else(|| PathBuf::from("/nonexistent-cloak-readonly-models"));
    let local_models = scan_installed_models(&models_dir, None)
        .unwrap_or_default()
        .into_iter()
        .map(|st| ModelInventoryEntry {
            id: st.spec.id,
            display_name: st.spec.display_name,
            role_title: st.spec.role_title,
            engine: st.spec.engine,
            installed: st.installed,
            installed_bytes: st.installed_bytes,
            total_bytes: st.spec.total_bytes,
            has_partials: st.has_partials,
            memory_gib_tenths: (st.spec.memory_gib * 10.0).round().max(0.0) as u32,
        })
        .collect();

    // Offline datasets / packs status (strictly read-only against `<host_dir>/offline-data`).
    let offline_packs = scan_offline_packs_readonly(host_dir, &config.offline_data_levels);

    let update_channel = evaluate_update_channel(
        effective_profile,
        config.offline_session_enforced,
        config.check_updates_automatically,
    );

    ReadOnlyHostSnapshot {
        host_dir_attached: host_dir.is_some(),
        config_found,
        read_only_enforced: true,
        security_profile,
        effective_profile,
        offline_session_enforced: config.offline_session_enforced,
        door_paused: config.door_paused,
        door_port: config.door_port,
        default_model: config.default_model,
        quick_bar_shortcut: config.quick_bar_shortcut,
        catalog_revision: catalog.catalog_revision,
        provider_count: catalog.providers.len(),
        catalog_model_count: catalog.models.len(),
        providers,
        local_models,
        offline_packs,
        update_channel,
        redacted_diagnostics: diagnostics,
    }
}

/// Builds a strictly redacted OS notification intent (zero secrets, addresses, or amounts).
pub fn build_redacted_notification(
    id: impl Into<String>,
    category: impl Into<String>,
    raw_title: &str,
    raw_body: &str,
    suppressed: bool,
) -> NotificationIntent {
    NotificationIntent {
        id: id.into(),
        category: category.into(),
        title: redact_diagnostic_text(raw_title),
        body: redact_diagnostic_text(raw_body),
        suppressed,
    }
}

/// Samples current process memory footprint and resident set size (MiB) natively on
/// macOS (`task_vm_info`), Linux (`/proc/self/status`), and Windows (`K32GetProcessMemoryInfo`)
/// without spawning any external subprocess.
pub fn sample_process_memory_mib() -> ProcessMemorySample {
    let (phys_footprint_mib, rss_mib) = read_native_process_memory_mib();
    ProcessMemorySample {
        phys_footprint_mib: phys_footprint_mib.map(round_mib_2),
        rss_mib: rss_mib.map(round_mib_2),
    }
}

/// Returns current process resident memory (RSS) in MiB using native OS inspection
/// (zero subprocess spawns across macOS, Linux, and Windows).
pub fn current_process_rss_mib() -> Option<f64> {
    let sample = sample_process_memory_mib();
    sample.rss_mib.or(sample.phys_footprint_mib)
}

fn round_mib_2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

#[cfg(target_os = "macos")]
fn read_native_process_memory_mib() -> (Option<f64>, Option<f64>) {
    #[repr(C)]
    struct TaskVmInfoData {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
        min_address: u64,
        max_address: u64,
        ledger_phys_footprint_peak: i64,
        ledger_purgeable_nonvolatile: i64,
        ledger_purgeable_nonvolatile_compressed: i64,
        ledger_purgeable_volatile: i64,
        ledger_purgeable_volatile_compressed: i64,
        ledger_tag_network_nonvolatile: i64,
        ledger_tag_network_nonvolatile_compressed: i64,
        ledger_tag_network_volatile: i64,
        ledger_tag_network_volatile_compressed: i64,
        ledger_tag_media_footprint: i64,
        ledger_tag_media_footprint_compressed: i64,
        ledger_tag_media_nofootprint: i64,
        ledger_tag_media_nofootprint_compressed: i64,
        ledger_tag_graphics_footprint: i64,
        ledger_tag_graphics_footprint_compressed: i64,
        ledger_tag_graphics_nofootprint: i64,
        ledger_tag_graphics_nofootprint_compressed: i64,
        ledger_tag_neural_footprint: i64,
        ledger_tag_neural_footprint_compressed: i64,
        ledger_tag_neural_nofootprint: i64,
        ledger_tag_neural_nofootprint_compressed: i64,
        limit_bytes_remaining: u64,
        decompressions: i32,
        ledger_swapins: i64,
        ledger_tag_neural_footprint_total: i64,
        ledger_tag_neural_footprint_total_peak: i64,
    }
    const TASK_VM_INFO: u32 = 22;
    unsafe extern "C" {
        fn mach_task_self() -> u32;
        fn task_info(
            target_task: u32,
            flavor: u32,
            task_info_out: *mut std::ffi::c_void,
            task_info_out_cnt: *mut u32,
        ) -> i32;
    }
    let mut info: TaskVmInfoData = unsafe { std::mem::zeroed() };
    let mut count = (std::mem::size_of::<TaskVmInfoData>() / std::mem::size_of::<u32>()) as u32;
    let kr = unsafe {
        task_info(
            mach_task_self(),
            TASK_VM_INFO,
            (&mut info as *mut TaskVmInfoData).cast(),
            &mut count,
        )
    };
    if kr == 0 {
        let mib = 1024.0 * 1024.0;
        (
            Some(info.phys_footprint as f64 / mib),
            Some(info.resident_size as f64 / mib),
        )
    } else {
        (None, None)
    }
}

#[cfg(target_os = "linux")]
fn read_native_process_memory_mib() -> (Option<f64>, Option<f64>) {
    let Ok(status) = fs::read_to_string("/proc/self/status") else {
        return (None, None);
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:")
            && let Some(kib_str) = rest.split_whitespace().next()
            && let Ok(kib) = kib_str.parse::<f64>()
        {
            return (None, Some(kib / 1024.0));
        }
    }
    (None, None)
}

#[cfg(target_os = "windows")]
fn read_native_process_memory_mib() -> (Option<f64>, Option<f64>) {
    #[repr(C)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            ppsmem_counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> i32;
    }
    let mut counters: ProcessMemoryCountersEx = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of::<ProcessMemoryCountersEx>() as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if ok != 0 {
        let mib = 1024.0 * 1024.0;
        (
            Some(counters.private_usage as f64 / mib),
            Some(counters.working_set_size as f64 / mib),
        )
    } else {
        (None, None)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn read_native_process_memory_mib() -> (Option<f64>, Option<f64>) {
    (None, None)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOfflineDataset {
    id: String,
    name: String,
    #[serde(default)]
    searchable: bool,
    #[serde(default)]
    files: Vec<RawOfflineFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOfflineFile {
    installed_name: String,
    #[serde(default)]
    bytes: u64,
}

fn scan_offline_packs_readonly(
    host_dir: Option<&Path>,
    levels: &BTreeMap<String, u8>,
) -> Vec<OfflinePackStatus> {
    let Ok(datasets) = serde_json::from_str::<Vec<RawOfflineDataset>>(OFFLINE_DATASETS_JSON) else {
        return Vec::new();
    };
    let root = host_dir.map(|d| d.join("offline-data"));
    datasets
        .into_iter()
        .map(|ds| {
            let mut installed_files = 0usize;
            let mut installed_bytes = 0u64;
            let mut total_bytes = 0u64;
            for f in &ds.files {
                total_bytes = total_bytes.saturating_add(f.bytes);
                if let Some(ref base) = root {
                    let candidate = base.join(&ds.id).join(&f.installed_name);
                    if let Ok(meta) = fs::metadata(&candidate) {
                        installed_files += 1;
                        installed_bytes = installed_bytes.saturating_add(if meta.is_file() {
                            meta.len()
                        } else {
                            f.bytes
                        });
                    }
                }
            }
            OfflinePackStatus {
                active_level: levels.get(&ds.id).copied().unwrap_or(0),
                id: ds.id,
                name: ds.name,
                searchable: ds.searchable,
                installed_files,
                total_files: ds.files.len(),
                installed_bytes,
                total_bytes,
            }
        })
        .collect()
}
