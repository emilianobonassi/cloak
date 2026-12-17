//! Cross-OS confined `tacit-prover` subprocess supervisor and binary integrity verifier.
//! Enforces SHA-256 verification, symlink/world-writable/size limits, Linux `bubblewrap` +
//! `setpgid` + `PR_SET_PDEATHSIG` + process-group reaping, Windows Job Object tree reaping,
//! and bounded ANSI/bidi-scrubbed log capture.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use cloak_core::security_profile::SecurityProfile;
use serde::Serialize;
use sha2::{Digest, Sha256};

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
    _job: Option<cloak_core::ProcessJobObject>,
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
    #[cfg(unix)]
    unsafe {
        let pgid = -(proc_slot.pid as libc::pid_t);
        let _ = libc::kill(pgid, libc::SIGKILL);
    }
    let _ = proc_slot.child.kill();
    let _ = proc_slot.child.wait();
    #[cfg(windows)]
    drop(proc_slot._job);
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
            match guard.running.as_ref() {
                None => false,
                Some(_) if offline || matches!(profile, SecurityProfile::LocalOnly) => true,
                Some(r) if r.pool_mining && !matches!(profile, SecurityProfile::PrivateCloud) => {
                    true
                }
                Some(_) => false,
            }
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
            "bubblewrap + process-group reaping (loopback 127.0.0.1:47815)".into()
        } else {
            "process-group + PR_SET_PDEATHSIG reaping (bubblewrap unavailable or restricted)".into()
        }
    }
    #[cfg(windows)]
    {
        "Windows Job Object tree reaping (loopback 127.0.0.1:47815)".into()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        "process-group reaping (loopback 127.0.0.1:47815)".into()
    }
}

pub(crate) fn verify_prover_binary(
    path: &Path,
    expected_sha256: Option<&str>,
) -> Result<(PathBuf, String, u64), AppError> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| AppError::InvalidInput("Prover binary path was not found.".into()))?;
    if meta.file_type().is_symlink() {
        return Err(AppError::InvalidInput(
            "Symlinks are rejected for security. Select the real tacit-prover executable.".into(),
        ));
    }
    if !meta.is_file() {
        return Err(AppError::InvalidInput(
            "Select a regular tacit-prover executable file.".into(),
        ));
    }
    let size = meta.len();
    if size == 0 || size > MAX_PROVER_BINARY_BYTES {
        return Err(AppError::InvalidInput(
            "Prover binary must be non-empty and 256 MiB or smaller.".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o002 != 0 {
            return Err(AppError::InvalidInput(
                "World-writable prover binaries are rejected. Restrict file permissions first."
                    .into(),
            ));
        }
    }
    let mut file = File::open(path)
        .map_err(|e| AppError::InvalidInput(format!("Could not read prover binary: {e}")))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| AppError::InvalidInput(format!("Hashing prover binary failed: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hex::encode(hasher.finalize());
    if let Some(exp) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        let clean = exp
            .strip_prefix("sha256:")
            .unwrap_or(exp)
            .to_ascii_lowercase();
        if clean.len() != 64 || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AppError::InvalidInput(
                "Expected SHA-256 must be 64 lowercase hex characters.".into(),
            ));
        }
        if digest != clean {
            return Err(AppError::InvalidInput(format!(
                "SHA-256 mismatch: expected {}…, got {}….",
                &clean[..12],
                &digest[..12]
            )));
        }
    }
    let canonical = fs::canonicalize(path)
        .map_err(|e| AppError::InvalidInput(format!("Could not resolve binary path: {e}")))?;
    Ok((canonical, digest, size))
}

pub(super) fn spawn_confined_prover(
    rt: &CloakRuntime,
    binary: &Path,
    binary_sha256: String,
    pool_mining: bool,
    payout_address: Option<&str>,
) -> Result<TacitProverStatusDto, AppError> {
    let mut worker_args = vec![
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        "47815".to_string(),
    ];
    if pool_mining {
        let payout = payout_address.ok_or_else(|| {
            AppError::InvalidInput("Valid payout address required for remote pool mining.".into())
        })?;
        worker_args.push("--pool-payout".into());
        worker_args.push(payout.into());
    }

    let work_dir = rt.data_dir.join("tacit").join("prover-work");
    cloak_core::storage::make_owner_only_dir(&work_dir)
        .map_err(|e| AppError::Storage(format!("Could not prepare prover dir: {e}")))?;

    let (mut cmd, sandbox_summary) =
        build_prover_command(binary, &work_dir, &worker_args, pool_mining);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let parent_pid = unsafe { libc::getpid() };
        unsafe {
            cmd.pre_exec(move || {
                let _ = libc::setpgid(0, 0);
                #[cfg(target_os = "linux")]
                {
                    let _ = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    if libc::getppid() != parent_pid {
                        libc::_exit(1);
                    }
                }
                #[cfg(not(target_os = "linux"))]
                let _ = parent_pid;
                Ok(())
            });
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Runtime(format!("Could not launch tacit-prover: {e}")))?;
    let pid = child.id();

    #[cfg(windows)]
    let job = cloak_core::ProcessJobObject::attach_pid(pid).ok();

    let logs = {
        let guard = rt.tacit.prover.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(&guard.logs)
    };
    if let Ok(mut ring) = logs.lock() {
        ring.clear();
    }
    push_log_line(
        &logs,
        format!("Started tacit-prover (pid {pid}) under {sandbox_summary}"),
    );

    if let Some(stdout) = child.stdout.take() {
        let logs_out = Arc::clone(&logs);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                push_log_line(&logs_out, sanitize_log_line(&line));
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let logs_err = Arc::clone(&logs);
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                push_log_line(&logs_err, sanitize_log_line(&line));
            }
        });
    }

    let prev = {
        let mut guard = rt.tacit.prover.lock().unwrap_or_else(|e| e.into_inner());
        guard.last_error = None;
        guard.last_exit_code = None;
        guard.running.replace(RunningProver {
            child,
            pid,
            pool_mining,
            sandbox_summary,
            binary_sha256,
            started_at: Utc::now().to_rfc3339(),
            #[cfg(windows)]
            _job: job,
        })
    };
    if let Some(old) = prev {
        terminate_running(old);
    }
    Ok(rt.tacit.prover_status())
}

fn build_prover_command(
    binary: &Path,
    work_dir: &Path,
    worker_args: &[String],
    pool_mining: bool,
) -> (Command, String) {
    #[cfg(target_os = "linux")]
    {
        if !pool_mining {
            let caps = cloak_core::probe_linux_sandbox_capabilities();
            let bin_dir = binary.parent().unwrap_or_else(|| Path::new("/"));
            let policy = cloak_core::LinuxSandboxPolicy::local_inference_worker(
                bin_dir,
                work_dir,
                Some(work_dir),
            );
            if caps.bwrap_path.is_some()
                && caps.unprivileged_userns_allowed != Some(false)
                && let (Some(bwrap), Ok(bwrap_args)) = (
                    cloak_core::locate_bwrap_binary(),
                    cloak_core::build_bwrap_args(&policy, binary, worker_args),
                )
            {
                let mut cmd = Command::new(bwrap);
                cmd.args(bwrap_args);
                return (
                    cmd,
                    "bubblewrap + process-group reaping (loopback 127.0.0.1:47815)".into(),
                );
            }
        }
        let mut cmd = Command::new(binary);
        cmd.env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", work_dir)
            .env("TMPDIR", work_dir)
            .current_dir(work_dir)
            .args(worker_args);
        let summary = if pool_mining {
            "process-group + PR_SET_PDEATHSIG reaping (direct pool mining opted in)".into()
        } else {
            "process-group + PR_SET_PDEATHSIG reaping (bubblewrap unavailable or restricted)".into()
        };
        (cmd, summary)
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new(binary);
        cmd.env_clear().current_dir(work_dir).args(worker_args);
        for key in ["SYSTEMROOT", "WINDIR", "PATH", "TEMP", "TMP"] {
            if let Ok(v) = std::env::var(key) {
                cmd.env(key, v);
            }
        }
        let summary = if pool_mining {
            "Windows Job Object tree reaping (direct pool mining opted in)".into()
        } else {
            "Windows Job Object tree reaping (loopback 127.0.0.1:47815)".into()
        };
        (cmd, summary)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let mut cmd = Command::new(binary);
        cmd.env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", work_dir)
            .current_dir(work_dir)
            .args(worker_args);
        let summary = if pool_mining {
            "process-group reaping (direct pool mining opted in)".into()
        } else {
            "process-group reaping (loopback 127.0.0.1:47815)".into()
        };
        (cmd, summary)
    }
}
