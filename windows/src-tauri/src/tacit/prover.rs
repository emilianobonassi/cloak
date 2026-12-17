//! Cross-OS managed `tacit-prover` subprocess supervisor and binary integrity stager.
//! Enforces required SHA-256 verification, strict basename/ownership/mode checks, `O_NOFOLLOW`
//! single-fd copy into an owner-only `0700` staging directory (`0500` executable), managed child
//! spawning (`cloak_core::spawn_managed_child`), Windows Job Object tree reaping, and bounded
//! ANSI/bidi-scrubbed log capture.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use cloak_core::security_profile::SecurityProfile;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{AppError, CloakRuntime};

const MAX_PROVER_BINARY_BYTES: u64 = 256 * 1_048_576;
const MAX_LOG_LINES: usize = 200;
pub(super) const PROVER_HEALTH_URL: &str = "http://127.0.0.1:47815/health";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TacitProverStatusDto {
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    pub pool_mining: bool,
    pub sandbox_summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub logs: Vec<String>,
}

struct RunningProver {
    child: Child,
    pid: u32,
    pool_mining: bool,
    sandbox_summary: String,
    binary_sha256: String,
    started_at: String,
    #[cfg(windows)]
    job: cloak_core::ProcessJobObject,
}

struct ProverState {
    running: Option<RunningProver>,
    last_exit_code: Option<i32>,
    last_error: Option<String>,
    logs: Arc<Mutex<VecDeque<String>>>,
}

impl Default for ProverState {
    fn default() -> Self {
        Self {
            running: None,
            last_exit_code: None,
            last_error: None,
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES))),
        }
    }
}

pub(crate) struct TacitRuntime {
    prover: Mutex<ProverState>,
}

impl Default for TacitRuntime {
    fn default() -> Self {
        Self {
            prover: Mutex::new(ProverState::default()),
        }
    }
}

pub(crate) fn sanitize_log_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(512));
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{001B}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        if matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        if c.is_control() && c != '\t' {
            continue;
        }
        if out.len() >= 512 {
            out.push('…');
            break;
        }
        out.push(c);
    }
    out
}

fn push_log_line(logs: &Arc<Mutex<VecDeque<String>>>, line: String) {
    if line.trim().is_empty() {
        return;
    }
    if let Ok(mut ring) = logs.lock() {
        if ring.len() >= MAX_LOG_LINES {
            ring.pop_front();
        }
        ring.push_back(line);
    }
}

fn terminate_running(mut proc_slot: RunningProver) {
    #[cfg(target_os = "linux")]
    unsafe {
        let pgid = -(proc_slot.pid as libc::pid_t);
        let _ = libc::kill(pgid, libc::SIGKILL);
    }
    let _ = proc_slot.child.kill();
    let _ = proc_slot.child.wait();
    #[cfg(windows)]
    proc_slot.job.terminate_all();
}

impl TacitRuntime {
    pub(crate) fn prover_status(&self) -> TacitProverStatusDto {
        let mut guard = self.prover.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref mut running) = guard.running
            && let Ok(Some(status)) = running.child.try_wait()
        {
            guard.last_exit_code = status.code();
            guard.running = None;
        }
        let logs = guard
            .logs
            .lock()
            .map(|r| r.iter().cloned().collect())
            .unwrap_or_default();
        if let Some(ref running) = guard.running {
            TacitProverStatusDto {
                running: true,
                pid: Some(running.pid),
                pool_mining: running.pool_mining,
                sandbox_summary: running.sandbox_summary.clone(),
                binary_sha256: Some(running.binary_sha256.clone()),
                started_at: Some(running.started_at.clone()),
                last_exit_code: guard.last_exit_code,
                last_error: guard.last_error.clone(),
                logs,
            }
        } else {
            TacitProverStatusDto {
                running: false,
                pid: None,
                pool_mining: false,
                sandbox_summary: default_platform_sandbox_summary(),
                binary_sha256: None,
                started_at: None,
                last_exit_code: guard.last_exit_code,
                last_error: guard.last_error.clone(),
                logs,
            }
        }
    }

    pub(crate) fn stop_prover(&self) -> TacitProverStatusDto {
        let stopped = {
            let mut guard = self.prover.lock().unwrap_or_else(|e| e.into_inner());
            guard.last_error = None;
            guard.running.take()
        };
        if let Some(proc_slot) = stopped {
            terminate_running(proc_slot);
        }
        self.prover_status()
    }

    pub(crate) fn on_policy_change(&self, profile: SecurityProfile, offline: bool) {
        let should_stop = {
            let guard = self.prover.lock().unwrap_or_else(|e| e.into_inner());
            guard.running.is_some()
                && (offline || !matches!(profile, SecurityProfile::PrivateCloud))
        };
        if should_stop {
            let _ = self.stop_prover();
        }
    }

    pub(crate) fn shutdown(&self) {
        let _ = self.stop_prover();
    }
}

fn default_platform_sandbox_summary() -> String {
    #[cfg(target_os = "linux")]
    {
        let caps = cloak_core::probe_linux_sandbox_capabilities();
        if caps.bwrap_path.is_some() && caps.unprivileged_userns_allowed != Some(false) {
            "Linux: bubblewrap FS/PID/IPC isolation (no netns) + process-group reaping \
             (All modes only)"
                .into()
        } else {
            "Linux: process-group + PR_SET_PDEATHSIG reaping (unsandboxed; All modes only)".into()
        }
    }
    #[cfg(windows)]
    {
        "Windows: Job Object tree reaping (no network/FS sandbox; All modes only)".into()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        "Process-group reaping (unsandboxed; All modes only)".into()
    }
}

fn ensure_owner_only_real_dir(dir: &Path, label: &str) -> Result<(), AppError> {
    if let Ok(meta) = fs::symlink_metadata(dir)
        && (meta.file_type().is_symlink() || !meta.is_dir())
    {
        return Err(AppError::Storage(format!(
            "{label} must be a real directory (symlinks rejected)."
        )));
    }
    cloak_core::storage::make_owner_only_dir(dir)
        .map_err(|e| AppError::Storage(format!("Could not prepare {label}: {e}")))?;
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| AppError::Storage(format!("Could not inspect {label}: {e}")))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(AppError::Storage(format!(
            "{label} must remain a real directory."
        )));
    }
    Ok(())
}

pub(crate) fn verify_and_stage_prover_binary(
    path: &Path,
    expected_sha256: &str,
    staging_dir: &Path,
) -> Result<(PathBuf, String, u64), AppError> {
    let trimmed = expected_sha256.trim();
    let clean_expected = trimmed
        .strip_prefix("sha256:")
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    if clean_expected.len() != 64 || !clean_expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::InvalidInput(
            "Expected SHA-256 checksum is required (64 hexadecimal characters).".into(),
        ));
    }
    let expected_name = if cfg!(windows) {
        "tacit-prover.exe"
    } else {
        "tacit-prover"
    };
    let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if file_name != expected_name {
        return Err(AppError::InvalidInput(format!(
            "Select the exact {expected_name} executable (got '{file_name}')."
        )));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            AppError::InvalidInput("Prover binary path must include a parent directory.".into())
        })?;

    #[cfg(unix)]
    let (mut src, size) = {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        let parent_meta = fs::symlink_metadata(parent).map_err(|_| {
            AppError::InvalidInput("Prover binary parent directory was not found.".into())
        })?;
        if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
            return Err(AppError::InvalidInput(
                "Prover binary parent directory must be a real directory (not a symlink).".into(),
            ));
        }
        let euid = unsafe { libc::geteuid() };
        if parent_meta.uid() != euid && parent_meta.uid() != 0 {
            return Err(AppError::InvalidInput(
                "Prover binary parent directory must be owned by you or root.".into(),
            ));
        }
        if parent_meta.permissions().mode() & 0o022 != 0 {
            return Err(AppError::InvalidInput(
                "Group- or world-writable prover parent directories are rejected.".into(),
            ));
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(|e| {
                if e.raw_os_error() == Some(libc::ELOOP) {
                    AppError::InvalidInput(
                        "Symlinks are rejected. Select the real tacit-prover executable.".into(),
                    )
                } else {
                    AppError::InvalidInput(format!("Could not open prover binary: {e}"))
                }
            })?;
        let meta = file
            .metadata()
            .map_err(|e| AppError::InvalidInput(format!("Could not inspect prover binary: {e}")))?;
        if !meta.is_file() {
            return Err(AppError::InvalidInput(
                "Select a regular tacit-prover executable file.".into(),
            ));
        }
        if meta.uid() != euid && meta.uid() != 0 {
            return Err(AppError::InvalidInput(
                "Prover binary must be owned by you or root.".into(),
            ));
        }
        if meta.permissions().mode() & 0o022 != 0 {
            return Err(AppError::InvalidInput(
                "Group- or world-writable prover binaries are rejected.".into(),
            ));
        }
        (file, meta.len())
    };
    #[cfg(not(unix))]
    let (mut src, size) = {
        let _ = parent;
        let sym = fs::symlink_metadata(path)
            .map_err(|_| AppError::InvalidInput("Prover binary path was not found.".into()))?;
        if sym.file_type().is_symlink() || !sym.is_file() {
            return Err(AppError::InvalidInput(
                "Select a regular tacit-prover.exe file (symlinks are rejected).".into(),
            ));
        }
        let file = OpenOptions::new()
            .read(true)
            .open(path)
            .map_err(|e| AppError::InvalidInput(format!("Could not open prover binary: {e}")))?;
        let meta = file
            .metadata()
            .map_err(|e| AppError::InvalidInput(format!("Could not inspect prover binary: {e}")))?;
        (file, meta.len())
    };

    if size == 0 || size > MAX_PROVER_BINARY_BYTES {
        return Err(AppError::InvalidInput(
            "Prover binary must be non-empty and 256 MiB or smaller.".into(),
        ));
    }
    ensure_owner_only_real_dir(staging_dir, "prover staging dir")?;

    let tmp_path = staging_dir.join(format!(".stage-{}.tmp", Uuid::new_v4().simple()));
    let mut dst_opts = OpenOptions::new();
    dst_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        dst_opts.mode(0o600);
    }
    let mut dst = dst_opts
        .open(&tmp_path)
        .map_err(|e| AppError::Storage(format!("Could not create staged prover file: {e}")))?;

    let copy_res = (|| -> Result<(String, u64), AppError> {
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 65_536];
        let mut copied = 0u64;
        loop {
            let n = src.read(&mut buf).map_err(|e| {
                AppError::InvalidInput(format!("Reading prover binary failed: {e}"))
            })?;
            if n == 0 {
                break;
            }
            copied = copied.saturating_add(n as u64);
            if copied > MAX_PROVER_BINARY_BYTES {
                return Err(AppError::InvalidInput(
                    "Prover binary exceeded 256 MiB safety limit while reading.".into(),
                ));
            }
            hasher.update(&buf[..n]);
            dst.write_all(&buf[..n])
                .map_err(|e| AppError::Storage(format!("Staging prover binary failed: {e}")))?;
        }
        dst.flush()
            .map_err(|e| AppError::Storage(format!("Flushing staged prover binary failed: {e}")))?;
        Ok((hex::encode(hasher.finalize()), copied))
    })();
    drop(dst);

    let (digest, copied) = match copy_res {
        Ok(pair) => pair,
        Err(e) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
    };
    if copied != size {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::InvalidInput(
            "Prover binary changed size while staging; retry with a stable file.".into(),
        ));
    }
    if digest != clean_expected {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::InvalidInput(format!(
            "SHA-256 mismatch: expected {}…, got {}….",
            &clean_expected[..12],
            &digest[..12]
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o500)) {
            let _ = fs::remove_file(&tmp_path);
            return Err(AppError::Storage(format!(
                "Could not mark staged prover executable: {e}"
            )));
        }
    }
    let final_name = if cfg!(windows) {
        format!("tacit-prover-{}.exe", &digest[..16])
    } else {
        format!("tacit-prover-{}", &digest[..16])
    };
    let final_path = staging_dir.join(final_name);
    #[cfg(windows)]
    let _ = fs::remove_file(&final_path);
    if let Err(e) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::Storage(format!(
            "Could not finalize staged prover binary: {e}"
        )));
    }
    Ok((final_path, digest, copied))
}

pub(super) fn spawn_managed_prover(
    rt: &CloakRuntime,
    binary: &Path,
    binary_sha256: String,
    pool_mining: bool,
    payout_address: Option<&str>,
) -> Result<TacitProverStatusDto, AppError> {
    let payout = if pool_mining {
        Some(payout_address.ok_or_else(|| {
            AppError::InvalidInput("Valid payout address required for remote pool mining.".into())
        })?)
    } else {
        None
    };
    let worker_args = vec!["serve".to_string()];

    // Stop any previous managed instance before spawning so port/file handles are released first.
    let _ = rt.tacit.stop_prover();

    let work_dir = rt.data_dir.join("tacit").join("prover-work");
    let tmp_dir = work_dir.join("tmp");
    ensure_owner_only_real_dir(&work_dir, "prover work dir")?;
    ensure_owner_only_real_dir(&tmp_dir, "prover temp dir")?;

    let (mut cmd, sandbox_summary) = build_prover_command(
        binary,
        &work_dir,
        &tmp_dir,
        &worker_args,
        pool_mining,
        payout,
    );
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cloak_core::spawn_managed_child(cmd)
        .map_err(|e| AppError::Runtime(format!("Could not launch tacit-prover: {e}")))?;
    let pid = child.id();

    #[cfg(windows)]
    let job = match cloak_core::ProcessJobObject::attach_pid(pid) {
        Ok(job) => job,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AppError::Runtime(format!(
                "Could not attach Windows Job Object to tacit-prover (pid {pid}): {e}"
            )));
        }
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let proc_slot = RunningProver {
        child,
        pid,
        pool_mining,
        sandbox_summary: sandbox_summary.clone(),
        binary_sha256,
        started_at: Utc::now().to_rfc3339(),
        #[cfg(windows)]
        job,
    };

    let logs = {
        let mut guard = rt.tacit.prover.lock().unwrap_or_else(|e| e.into_inner());
        let (live_profile, live_offline) = super::effective_policy(rt);
        if live_offline || !matches!(live_profile, SecurityProfile::PrivateCloud) {
            drop(guard);
            terminate_running(proc_slot);
            return Err(AppError::SecurityProfileBlocked(
                "Security profile changed before tacit-prover registered; process terminated."
                    .into(),
            ));
        }
        if guard.running.is_some() {
            drop(guard);
            terminate_running(proc_slot);
            return Err(AppError::InvalidInput(
                "Another managed tacit-prover is already running; stop it first.".into(),
            ));
        }
        guard.last_error = None;
        guard.last_exit_code = None;
        guard.running = Some(proc_slot);
        Arc::clone(&guard.logs)
    };

    if let Ok(mut ring) = logs.lock() {
        ring.clear();
    }
    push_log_line(
        &logs,
        format!("Started managed tacit-prover (pid {pid}) under {sandbox_summary}"),
    );

    if let Some(out) = stdout {
        let logs_out = Arc::clone(&logs);
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                push_log_line(&logs_out, sanitize_log_line(&line));
            }
        });
    }
    if let Some(err) = stderr {
        let logs_err = Arc::clone(&logs);
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                push_log_line(&logs_err, sanitize_log_line(&line));
            }
        });
    }
    Ok(rt.tacit.prover_status())
}

fn build_prover_command(
    binary: &Path,
    work_dir: &Path,
    tmp_dir: &Path,
    worker_args: &[String],
    pool_mining: bool,
    payout_address: Option<&str>,
) -> (Command, String) {
    #[cfg(target_os = "linux")]
    {
        if !pool_mining {
            let caps = cloak_core::probe_linux_sandbox_capabilities();
            let bin_dir = binary.parent().unwrap_or_else(|| Path::new("/"));
            let policy = cloak_core::LinuxSandboxPolicy::local_inference_worker(
                bin_dir,
                work_dir,
                Some(work_dir.to_path_buf()),
            );
            if caps.bwrap_path.is_some()
                && caps.unprivileged_userns_allowed != Some(false)
                && let (Some(bwrap), Ok(mut bwrap_args)) = (
                    cloak_core::locate_bwrap_binary(),
                    cloak_core::build_bwrap_args(&policy, binary, worker_args),
                )
            {
                let work_s = work_dir.to_string_lossy().into_owned();
                let tmp_s = tmp_dir.to_string_lossy().into_owned();
                if let Some(sep) = bwrap_args.iter().position(|a| a == "--") {
                    let mut extra = vec![
                        "--chdir".into(),
                        work_s.clone(),
                        "--setenv".into(),
                        "TACIT_PROVER_DIR".into(),
                        work_s.clone(),
                        "--setenv".into(),
                        "HOME".into(),
                        work_s,
                        "--setenv".into(),
                        "TMPDIR".into(),
                        tmp_s,
                    ];
                    if let Some(payout) = payout_address.filter(|_| pool_mining) {
                        extra.extend(["--setenv".into(), "TACIT_MINE".into(), payout.into()]);
                    }
                    bwrap_args.splice(sep..sep, extra);
                }
                let mut cmd = Command::new(bwrap);
                cmd.args(bwrap_args);
                return (
                    cmd,
                    "Linux: bubblewrap FS/PID/IPC isolation (no netns) + process-group reaping \
                     (All modes only)"
                        .into(),
                );
            }
        }
        let mut cmd = Command::new(binary);
        cmd.env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", work_dir)
            .env("TMPDIR", tmp_dir)
            .env("TACIT_PROVER_DIR", work_dir)
            .current_dir(work_dir)
            .args(worker_args);
        if let Some(payout) = payout_address.filter(|_| pool_mining) {
            cmd.env("TACIT_MINE", payout);
        }
        let summary = if pool_mining {
            "Linux: process-group + PR_SET_PDEATHSIG reaping (unsandboxed; direct pool mining)"
                .into()
        } else {
            "Linux: process-group + PR_SET_PDEATHSIG reaping (unsandboxed; All modes only)".into()
        };
        (cmd, summary)
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new(binary);
        cmd.env_clear()
            .env("HOME", work_dir)
            .env("TMPDIR", tmp_dir)
            .env("TACIT_PROVER_DIR", work_dir)
            .current_dir(work_dir)
            .args(worker_args);
        for key in ["SYSTEMROOT", "WINDIR", "PATH", "TEMP", "TMP"] {
            if let Ok(v) = std::env::var(key) {
                cmd.env(key, v);
            }
        }
        if let Some(payout) = payout_address.filter(|_| pool_mining) {
            cmd.env("TACIT_MINE", payout);
        }
        let summary = if pool_mining {
            "Windows: Job Object tree reaping (no network/FS sandbox; direct pool mining)".into()
        } else {
            "Windows: Job Object tree reaping (no network/FS sandbox; All modes only)".into()
        };
        (cmd, summary)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let mut cmd = Command::new(binary);
        cmd.env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", work_dir)
            .env("TMPDIR", tmp_dir)
            .env("TACIT_PROVER_DIR", work_dir)
            .current_dir(work_dir)
            .args(worker_args);
        if let Some(payout) = payout_address.filter(|_| pool_mining) {
            cmd.env("TACIT_MINE", payout);
        }
        let summary = if pool_mining {
            "Process-group reaping (unsandboxed; direct pool mining)".into()
        } else {
            "Process-group reaping (unsandboxed; All modes only)".into()
        };
        (cmd, summary)
    }
}
