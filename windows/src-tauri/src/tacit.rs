//! Tauri v2 IPC bridge and cross-OS confined `tacit-prover` supervisor for Tacit & STARFISH V2
//! on Windows and Linux. Delegates all registry, archive verification, Tor-only RPC, vanity salt
//! mining, and `ApprovalBindingV3` operation journaling to `cloak_core`.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::starfish::{self, MAX_ARCHIVE_BYTES, has_forbidden_control_or_bidi};
use cloak_core::starfish_journal;
use cloak_core::starfish_live::{self, VanityMineRequest, eip55_checksum, parse_address_strict};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri::State;

use crate::{AppError, CloakRuntime, agent_home_policy};

const MAX_PROVER_BINARY_BYTES: u64 = 256 * 1_048_576;
const MAX_LOG_LINES: usize = 200;
const PROVER_HEALTH_URL: &str = "http://127.0.0.1:47815/health";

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

fn spawn_confined_prover(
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

fn effective_tor_proxy(rt: &CloakRuntime) -> Option<String> {
    rt.tor_manager.status().unix_socks_path.or_else(|| {
        rt.tor_manager
            .socks_addr()
            .map(|a| format!("socks5h://{a}"))
    })
}

fn effective_policy(rt: &CloakRuntime) -> (SecurityProfile, bool) {
    let cfg = rt.door_state.config();
    let offline = cfg.offline_session_enforced;
    let profile = if offline {
        SecurityProfile::LocalOnly
    } else {
        cfg.security_profile()
    };
    (profile, offline)
}

fn sync_live_policy(rt: &CloakRuntime) -> Result<cloak_core::PolicySnapshot, AppError> {
    let cfg = rt.door_state.config();
    let ctx = agent_home_policy::host_policy_context(rt, &cfg);
    agent_home_policy::observe_live_policy(&rt.data_dir, &cfg, &ctx, Utc::now())
        .map_err(|e| AppError::Runtime(format!("Could not sync PolicyEpochStore: {e}")))
}

fn read_archive_file_safe(path: &Path) -> Result<String, AppError> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| AppError::InvalidInput("Selected archive file was not found.".into()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(AppError::InvalidInput(
            "Select a regular JSON archive file (symlinks are rejected).".into(),
        ));
    }
    if meta.len() > MAX_ARCHIVE_BYTES as u64 {
        return Err(AppError::InvalidInput(
            "Archive file exceeds Cloak's 1 MiB safety limit.".into(),
        ));
    }
    fs::read_to_string(path)
        .map_err(|e| AppError::InvalidInput(format!("Could not read archive UTF-8 text: {e}")))
}

pub(crate) async fn run_tacit_action(
    rt: &CloakRuntime,
    action: &str,
    params: Value,
) -> Result<Value, AppError> {
    fn to_val<T: Serialize>(v: T) -> Result<Value, AppError> {
        serde_json::to_value(v).map_err(|e| AppError::Runtime(e.to_string()))
    }
    let str_arg = |k: &str| params.get(k).and_then(Value::as_str);
    let j_err = |e: starfish_journal::StarfishJournalError| {
        AppError::InvalidInput(format!("{}: {}", e.code, e.message))
    };

    match action {
        "registry" => to_val(starfish::registry_snapshot()),
        "host_status" => {
            let (profile, offline) = effective_policy(rt);
            let tor_proxy = effective_tor_proxy(rt);
            let snap = sync_live_policy(rt).ok();
            let view =
                starfish_journal::build_journal_view(&rt.data_dir, Utc::now()).map_err(j_err)?;
            Ok(json!({
                "securityProfile": profile,
                "offlineSessionEnforced": offline,
                "torRunning": tor_proxy.is_some(),
                "platform": std::env::consts::OS,
                "livePolicyEpoch": snap.map(|s| s.policy_epoch),
                "proverStatus": rt.tacit.prover_status(),
                "journalView": view,
            }))
        }
        "live_status" => {
            let (profile, offline) = effective_policy(rt);
            let tor_proxy = effective_tor_proxy(rt);
            let req_id = str_arg("requestId").map(ToOwned::to_owned);
            let snap = starfish_live::fetch_starfish_live_status(
                profile,
                offline,
                tor_proxy.as_deref(),
                req_id.as_deref(),
            )
            .await
            .map_err(|e| AppError::Runtime(format!("{}: {}", e.code, e.message)))?;
            let view =
                starfish_journal::record_live_snapshot(&rt.data_dir, snap.clone(), Utc::now())
                    .map_err(j_err)?;
            Ok(json!({ "snapshot": snap, "journalView": view }))
        }
        "pq_coverage" => {
            let (profile, offline) = effective_policy(rt);
            let tor_proxy = effective_tor_proxy(rt);
            let account = str_arg("account")
                .ok_or_else(|| AppError::InvalidInput("Enter a 0x Ethereum address.".into()))?;
            let req_id = str_arg("requestId").map(ToOwned::to_owned);
            let report = starfish_live::fetch_pq_coverage(
                profile,
                offline,
                tor_proxy.as_deref(),
                account,
                req_id.as_deref(),
            )
            .await
            .map_err(|e| AppError::Runtime(format!("{}: {}", e.code, e.message)))?;
            to_val(report)
        }
        "mine_vanity_batch" => {
            let req: VanityMineRequest = serde_json::from_value(params)
                .map_err(|e| AppError::InvalidInput(format!("Invalid vanity request: {e}")))?;
            let res = tokio::task::spawn_blocking(move || starfish_live::mine_vanity_batch(&req))
                .await
                .map_err(|e| AppError::Runtime(e.to_string()))?
                .map_err(AppError::InvalidInput)?;
            to_val(res)
        }
        "cancel" => {
            if let Some(req_id) = str_arg("requestId") {
                starfish_live::cancel_live_request(req_id);
            }
            Ok(json!({ "canceled": true }))
        }
        "verify_archive" => {
            let raw = str_arg("rawJson").unwrap_or("");
            let report = starfish::verify_archive(raw).map_err(AppError::InvalidInput)?;
            to_val(report)
        }
        "verify_archive_file" => {
            let path_s = str_arg("path")
                .ok_or_else(|| AppError::InvalidInput("Missing archive file path.".into()))?;
            let raw = read_archive_file_safe(Path::new(path_s))?;
            let save = params
                .get("saveToJournal")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if save {
                let (report, added, view) =
                    starfish_journal::ingest_verified_archive(&rt.data_dir, &raw, Utc::now())
                        .map_err(j_err)?;
                Ok(json!({ "report": report, "newlyAdded": added, "journalView": view }))
            } else {
                let report = starfish::verify_archive(&raw).map_err(AppError::InvalidInput)?;
                Ok(json!({ "report": report, "newlyAdded": 0 }))
            }
        }
        act if act.starts_with("journal_") => {
            let (profile, offline) = effective_policy(rt);
            if matches!(act, "journal_stage_op" | "journal_revalidate_op") {
                let _ = sync_live_policy(rt)?;
            } else if act == "journal_reconcile" {
                let _ = sync_live_policy(rt);
            }
            starfish_journal::dispatch_journal_action(
                &rt.data_dir,
                act,
                &params,
                profile,
                offline,
                Utc::now(),
            )
            .map_err(j_err)
        }
        "prover_status" => to_val(rt.tacit.prover_status()),
        "prover_stop" => to_val(rt.tacit.stop_prover()),
        "prover_health" => {
            let (profile, offline) = effective_policy(rt);
            if offline || matches!(profile, SecurityProfile::LocalOnly) {
                return Err(AppError::SecurityProfileBlocked(
                    "Local prover health probe is paused in Local only / Offline mode.".into(),
                ));
            }
            let client = cloak_core::build_strict_loopback_client(Duration::from_secs(3))
                .map_err(|e| AppError::Runtime(e.to_string()))?;
            let resp = client.get(PROVER_HEALTH_URL).send().await.map_err(|_| {
                AppError::Runtime("No local tacit-prover answered on 127.0.0.1:47815.".into())
            })?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let clean = sanitize_log_line(&text.chars().take(180).collect::<String>());
            Ok(json!({
                "healthy": (200..300).contains(&status),
                "httpStatus": status,
                "summary": if clean.is_empty() { format!("HTTP {status} on 127.0.0.1:47815") } else { clean },
            }))
        }
        "prover_start" => {
            let (profile, offline) = effective_policy(rt);
            if offline || matches!(profile, SecurityProfile::LocalOnly) {
                return Err(AppError::SecurityProfileBlocked(
                    "Switch out of Local only / Offline mode to start managed proving.".into(),
                ));
            }
            let pool_mining = params
                .get("poolMiningOptIn")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let payout = if pool_mining {
                if !matches!(profile, SecurityProfile::PrivateCloud) {
                    return Err(AppError::SecurityProfileBlocked(
                        "Remote pool mining requires All modes. Uncheck pool mining for loopback."
                            .into(),
                    ));
                }
                let raw = str_arg("payoutAddress").unwrap_or("");
                let bytes = parse_address_strict(raw, false).map_err(AppError::InvalidInput)?;
                let op_id = str_arg("approvalOpId").ok_or_else(|| {
                    AppError::InvalidInput(
                        "Stage and confirm a Prover Pool Mining operation before launching.".into(),
                    )
                })?;
                let _ = sync_live_policy(rt)?;
                let _ = starfish_journal::revalidate_operation_for_execution(
                    &rt.data_dir,
                    op_id,
                    profile,
                    offline,
                    Utc::now(),
                )
                .map_err(j_err)?;
                Some(eip55_checksum(&bytes))
            } else {
                None
            };
            let bin_raw = str_arg("binaryPath").ok_or_else(|| {
                AppError::InvalidInput("Select a local tacit-prover binary.".into())
            })?;
            if has_forbidden_control_or_bidi(bin_raw) {
                return Err(AppError::InvalidInput(
                    "Remove hidden control or bidirectional override characters from path.".into(),
                ));
            }
            let expected_sha = str_arg("expectedSha256");
            let (canonical, digest, _) = verify_prover_binary(Path::new(bin_raw), expected_sha)?;
            let status =
                spawn_confined_prover(rt, &canonical, digest, pool_mining, payout.as_deref())?;
            to_val(status)
        }
        _ => Err(AppError::InvalidInput(format!(
            "Unsupported tacit_action '{action}'."
        ))),
    }
}

#[tauri::command]
pub(crate) async fn tacit_action(
    action: String,
    params: Value,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    run_tacit_action(&runtime, &action, params).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn sanitize_log_line_strips_ansi_and_bidi_override() {
        let dirty = "\u{001B}[31mALERT\u{001B}[0m \u{202E}evil\u{0007} ok";
        assert_eq!(sanitize_log_line(dirty), "ALERT evil ok");
    }

    #[test]
    fn verify_prover_binary_checks_sha256_and_rejects_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("tacit-prover");
        let mut f = File::create(&bin).unwrap();
        f.write_all(b"synthetic-prover-bytes").unwrap();
        let (_, sha, size) = verify_prover_binary(&bin, None).unwrap();
        assert_eq!(size, 22);
        assert!(verify_prover_binary(&bin, Some(&sha)).is_ok());
        assert!(verify_prover_binary(&bin, Some(&"00".repeat(32))).is_err());
    }

    #[tokio::test]
    async fn tacit_action_enforces_local_only_and_journals_ops() {
        let dir = tempfile::tempdir().unwrap();
        let rt = CloakRuntime::new(dir.path().to_path_buf(), dir.path().to_path_buf());
        let reg = run_tacit_action(&rt, "registry", json!({})).await.unwrap();
        assert_eq!(reg["contracts"].as_array().unwrap().len(), 14);
        assert_eq!(reg["actionGraph"].as_array().unwrap().len(), 5);

        // Default profile is LocalOnly -> live_status and staging must be blocked.
        assert!(
            run_tacit_action(&rt, "live_status", json!({}))
                .await
                .is_err()
        );
        assert!(
            run_tacit_action(
                &rt,
                "journal_stage_op",
                json!({
                    "kind": "starfishExit",
                    "asset": "ETH",
                    "amountHuman": "1.0",
                    "destination": "0x0000000000000c9e1d42cbd694a1dd3715e22d83"
                }),
            )
            .await
            .is_err()
        );

        // Switch to AnonCloud -> stage & revalidate succeed; pool mining still blocked.
        rt.door_state.update_config(|c| {
            c.set_security_profile(SecurityProfile::AnonCloud);
            c.offline_session_enforced = false;
        });
        let staged = run_tacit_action(
            &rt,
            "journal_stage_op",
            json!({
                "kind": "starfishExit",
                "asset": "ETH",
                "amountHuman": "1.0",
                "destination": "0x0000000000000c9e1d42cbd694a1dd3715e22d83"
            }),
        )
        .await
        .unwrap();
        let op_id = staged["operation"]["opId"].as_str().unwrap().to_string();
        let armed = run_tacit_action(&rt, "journal_revalidate_op", json!({ "opId": op_id }))
            .await
            .unwrap();
        assert_eq!(armed["operation"]["phase"], json!("awaitingExecution"));
    }
}
