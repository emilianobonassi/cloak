//! Local-only MCP tools for Regents Cloak's Darkbloom integration (`cloak_darkbloom_*`).
//!
//! Talks strictly to Darkbloom's loopback control API (`127.0.0.1:<port>/control/v1/...`) after
//! validating owner-only (`0600`, owner UID, non-symlink, live PID)
//! `~/.darkbloom/desktop/connection.json`.
//! Clearnet-triggering endpoints (`/cloud`, `/network`, `/insights-*`, `autopilot_resume`,
//! `autopilot_models`) are strictly blocked unless Security Profile is `PrivateCloud` and
//! `offline_session_enforced` is `false`.

use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::app_platform::{
    DomainMcpCallContext, EgressTransport, evaluate_egress_policy, mcp_tool_def,
    reject_symlink_path,
};
use crate::security_profile::SecurityProfile;

pub const DARKBLOOM_MCP_READ_TOOLS: &[&str] = &[
    "cloak_darkbloom_status",
    "cloak_darkbloom_models",
    "cloak_darkbloom_hardware",
    "cloak_darkbloom_earnings",
];

pub const DARKBLOOM_MCP_PROPOSE_TOOLS: &[&str] = &[
    "cloak_darkbloom_switch_model",
    "cloak_darkbloom_autopilot",
];

const MAX_CONNECTION_JSON_BYTES: u64 = 4096;
const MAX_HTTP_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Matches Darkbloom's real `~/.darkbloom/desktop/connection.json` schema
/// (and `DarkbloomControl.discover()` in Swift):
/// `{"version": 1, "port": <u16>, "token": "<>=32 chars>", "pid": <u32>, "instance": "<opt>"}`.
#[derive(Debug, Clone, Deserialize)]
struct ConnectionFile {
    version: u32,
    port: u16,
    token: String,
    pid: u32,
    #[serde(default)]
    instance: Option<String>,
}

pub fn darkbloom_mcp_tool_definitions() -> Vec<Value> {
    vec![
        mcp_tool_def(
            "cloak_darkbloom_status",
            "Read local Darkbloom serving status, active models, Autopilot state, and Cloak security posture (loopback-only; never exposes auth tokens).",
            json!({}),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_darkbloom_models",
            "List Darkbloom models on this Mac with RAM fit, download state, and optional per-chip daily earnings (network earnings require All modes with Offline Session off).",
            json!({
                "onlyDownloaded": { "type": "boolean", "description": "When true, return only models downloaded on this Mac." },
                "includeNetworkEarnings": { "type": "boolean", "description": "Include per-chip 24h median earnings when network serving is allowed (default true)." }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_darkbloom_hardware",
            "Read live local Apple Silicon GPU, power, clock, DRAM bandwidth, CPU/ANE, thermal, and fan telemetry from Darkbloom's loopback API.",
            json!({
                "includeCooling": { "type": "boolean", "description": "Also query local fan RPM and temperature sensors (default true)." }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_darkbloom_earnings",
            "Read Darkbloom payout balance, settled earnings, multi-Mac fleet summary, 7d/30d insights, and optional local request history (requires All modes with Offline Session off).",
            json!({
                "window": { "type": "string", "enum": ["7d", "30d"], "description": "Insights aggregation window (default 7d)." },
                "includeHistory": { "type": "boolean", "description": "Also include recent local request metadata (default false)." }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_darkbloom_switch_model",
            "Hot-swap the active downloaded Darkbloom model over the local loopback control API without restarting the daemon.",
            json!({
                "model": { "type": "string", "description": "Exact Darkbloom model ID to serve (must be downloaded on this Mac)." },
                "dryRun": { "type": "boolean", "description": "Validate inputs and report planned action without mutating Darkbloom." }
            }),
            &["model"],
            true,
        ),
        mcp_tool_def(
            "cloak_darkbloom_autopilot",
            "Control Darkbloom Model Autopilot (pause, resume, disable, sync pool, pin, or unpin models). Network-triggering resume/sync actions require All modes with Offline Session off.",
            json!({
                "action": { "type": "string", "enum": ["pause", "resume", "disable", "sync", "pin", "unpin"], "description": "Autopilot action to perform." },
                "models": { "type": "array", "items": { "type": "string" }, "description": "Model IDs required for pin/unpin actions." }
            }),
            &["action"],
            true,
        ),
    ]
}

fn connection_file_path(home_dir: &Path) -> PathBuf {
    home_dir.join(".darkbloom").join("desktop").join("connection.json")
}

fn load_connection(home_dir: &Path) -> Result<ConnectionFile, (u16, &'static str, String)> {
    let path = connection_file_path(home_dir);
    reject_symlink_path(&path).map_err(|e| {
        (403, "darkbloom_connection_unsafe", format!("Refusing Darkbloom connection file: {e}"))
    })?;

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }

    let file = opts.open(&path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            (
                503,
                "darkbloom_not_running",
                "Darkbloom desktop control service is not running on this Mac.".into(),
            )
        } else {
            (500, "darkbloom_connection_read_failed", format!("Could not open Darkbloom connection file: {e}"))
        }
    })?;

    let meta = file.metadata().map_err(|e| {
        (500, "darkbloom_connection_read_failed", format!("Could not stat Darkbloom connection file: {e}"))
    })?;
    if !meta.file_type().is_file() {
        return Err((403, "darkbloom_connection_unsafe", "Darkbloom connection path must be a regular file.".into()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let euid = unsafe { libc::geteuid() };
        if meta.uid() != euid {
            return Err((403, "darkbloom_connection_unsafe", "Darkbloom connection file is not owned by the current user.".into()));
        }
        if (meta.mode() & 0o077) != 0 {
            return Err((403, "darkbloom_connection_unsafe", "Darkbloom connection file permissions are too open (must be 0600).".into()));
        }
    }
    if meta.len() > MAX_CONNECTION_JSON_BYTES {
        return Err((403, "darkbloom_connection_unsafe", "Darkbloom connection file exceeds 4 KiB cap.".into()));
    }

    let mut bytes = Vec::new();
    file.take(MAX_CONNECTION_JSON_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| (500, "darkbloom_connection_read_failed", format!("Could not read Darkbloom connection file: {e}")))?;
    if bytes.len() as u64 > MAX_CONNECTION_JSON_BYTES {
        return Err((403, "darkbloom_connection_unsafe", "Darkbloom connection file exceeded size limit.".into()));
    }

    let conn: ConnectionFile = serde_json::from_slice(&bytes).map_err(|_| {
        (502, "darkbloom_connection_invalid", "Darkbloom connection metadata is malformed.".into())
    })?;
    if conn.version != 1 || conn.port == 0 || conn.pid == 0 {
        return Err((502, "darkbloom_connection_invalid", "Unsupported Darkbloom desktop protocol version, port, or PID.".into()));
    }
    if conn.token.len() < 32
        || conn.token.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
    {
        return Err((502, "darkbloom_connection_invalid", "Invalid Darkbloom control token metadata.".into()));
    }
    #[cfg(unix)]
    {
        let pid_t = libc::pid_t::try_from(conn.pid).map_err(|_| {
            (502, "darkbloom_connection_invalid", "Invalid Darkbloom PID.".into())
        })?;
        if unsafe { libc::kill(pid_t, 0) } != 0
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            return Err((
                503,
                "darkbloom_not_running",
                "Darkbloom desktop control service is not running on this Mac.".into(),
            ));
        }
    }
    Ok(conn)
}

pub fn validate_model_id(raw: &str) -> Result<String, (u16, &'static str, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err((400, "invalid_model_id", "Model ID must be 1..=128 characters.".into()));
    }
    if trimmed.starts_with('-') || trimmed.contains("..") {
        return Err((400, "invalid_model_id", "Model ID contains a disallowed prefix or path segment.".into()));
    }
    if !trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'/' | b'-')) {
        return Err((400, "invalid_model_id", "Model ID contains disallowed characters.".into()));
    }
    Ok(trimmed.to_string())
}

fn decode_chunked_body(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut saw_terminator = false;
    while i < raw.len() {
        let Some(rel_end) = raw[i..].windows(2).position(|w| w == b"\r\n") else {
            return Err("Truncated chunk header".into());
        };
        let line = std::str::from_utf8(&raw[i..i + rel_end]).map_err(|_| "Invalid UTF-8 chunk size")?;
        let hex_part = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(hex_part, 16).map_err(|_| "Invalid hex chunk size")?;
        i += rel_end + 2;
        if size == 0 {
            saw_terminator = true;
            break;
        }
        if i.saturating_add(size) > raw.len() || out.len().saturating_add(size) > MAX_HTTP_RESPONSE_BYTES {
            return Err("Chunk exceeds response bounds".into());
        }
        out.extend_from_slice(&raw[i..i + size]);
        i += size;
        if i + 2 > raw.len() || &raw[i..i + 2] != b"\r\n" {
            return Err("Missing chunk CRLF terminator".into());
        }
        i += 2;
    }
    if !saw_terminator {
        return Err("Missing terminating zero-length chunk".into());
    }
    Ok(out)
}

fn loopback_json_request(
    conn: &ConnectionFile,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, (u16, &'static str, String)> {
    debug_assert!(path.starts_with("/control/v1/"));
    if !path.starts_with("/control/v1/")
        || path.bytes().any(|b| b == b'\r' || b == b'\n' || b == b' ' || b == 0)
    {
        return Err((400, "invalid_control_path", "Invalid Darkbloom control API path.".into()));
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], conn.port));
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|_| {
        (503, "darkbloom_unreachable", "Could not connect to Darkbloom's local control API on 127.0.0.1.".into())
    })?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let payload = match body {
        Some(v) => serde_json::to_vec(v).map_err(|e| (400, "invalid_request", e.to_string()))?,
        None => Vec::new(),
    };

    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nAccept: application/json\r\nConnection: close\r\n",
        conn.port, conn.token
    );
    if !payload.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .and_then(|_| if payload.is_empty() { Ok(()) } else { stream.write_all(&payload) })
        .map_err(|_| (503, "darkbloom_io_error", "Failed to write request to local Darkbloom control API.".into()))?;

    let mut raw = Vec::new();
    stream
        .take((MAX_HTTP_RESPONSE_BYTES + 65_536) as u64)
        .read_to_end(&mut raw)
        .map_err(|_| (504, "darkbloom_timeout", "Timed out waiting for local Darkbloom control API.".into()))?;

    let Some(header_end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err((502, "darkbloom_bad_response", "Malformed HTTP response from local Darkbloom control API.".into()));
    };
    let header_text = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = header_text.lines();
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(502);
    let is_chunked = lines.any(|l| {
        l.split_once(':')
            .is_some_and(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"))
    });

    let body_slice = &raw[header_end + 4..];
    let body_bytes = if is_chunked {
        decode_chunked_body(body_slice)
            .map_err(|e| (502, "darkbloom_bad_response", format!("Invalid chunked response: {e}")))?
    } else if body_slice.len() > MAX_HTTP_RESPONSE_BYTES {
        return Err((502, "darkbloom_response_too_large", "Darkbloom response exceeded 2 MiB limit.".into()));
    } else {
        body_slice.to_vec()
    };

    if !(200..300).contains(&status) {
        let parsed = serde_json::from_slice::<Value>(&body_bytes).ok();
        let detail = parsed
            .as_ref()
            .and_then(|p| p.get("error").or_else(|| p.get("message")))
            .and_then(Value::as_str)
            .map(|s| s.trim().chars().take(240).collect::<String>())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Darkbloom control API returned HTTP {status}."));
        return Err((status, "darkbloom_api_error", detail));
    }

    serde_json::from_slice::<Value>(&body_bytes).map_err(|_| {
        (502, "darkbloom_bad_response", "Darkbloom control API returned malformed JSON.".into())
    })
}

fn require_network_serving(
    ctx: &DomainMcpCallContext,
    feature: &str,
) -> Result<(), (u16, &'static str, String)> {
    let eff_profile = ctx.security_profile.unwrap_or(SecurityProfile::LocalOnly);
    let egress = evaluate_egress_policy(
        eff_profile,
        ctx.offline_session_enforced,
        false,
        false,
        EgressTransport::DirectPrivateCloudOnly,
    );
    if !egress.allowed {
        return Err((
            403,
            "network_gate_blocked",
            format!(
                "{feature} requires All modes (PrivateCloud) with Offline Session off ({}).",
                egress.reason.unwrap_or(egress.code)
            ),
        ));
    }
    Ok(())
}

fn is_model_downloaded(state: &Value, model_id: &str) -> bool {
    state
        .get("models")
        .and_then(Value::as_array)
        .is_some_and(|arr| {
            arr.iter().any(|m| {
                m.get("id").and_then(Value::as_str) == Some(model_id)
                    && m.get("downloaded").and_then(Value::as_bool) == Some(true)
            })
        })
}

pub fn dispatch_darkbloom_mcp_tool(
    _data_dir: &Path,
    home_dir: &Path,
    name: &str,
    args: &Value,
    ctx: &DomainMcpCallContext,
) -> Result<Value, (u16, &'static str, String)> {
    let eff_profile = ctx.security_profile.unwrap_or(SecurityProfile::LocalOnly);
    let egress = evaluate_egress_policy(
        eff_profile,
        ctx.offline_session_enforced,
        false,
        false,
        EgressTransport::DirectPrivateCloudOnly,
    );

    // Enforce clearnet policy BEFORE probing ~/.darkbloom/desktop/connection.json so
    // LocalOnly / AnonCloud / Offline Session always receive 403 network_gate_blocked.
    match name {
        "cloak_darkbloom_earnings" => {
            require_network_serving(ctx, "Darkbloom cloud earnings & insights")?;
        }
        "cloak_darkbloom_autopilot" => {
            if let Some(act) = args.get("action").and_then(Value::as_str) {
                match act {
                    "resume" => require_network_serving(ctx, "Resuming Darkbloom Autopilot")?,
                    "sync" => require_network_serving(ctx, "Syncing Darkbloom Autopilot pool")?,
                    _ => {}
                }
            }
        }
        _ => {}
    }

    let conn = load_connection(home_dir)?;

    match name {
        "cloak_darkbloom_status" => {
            let state = loopback_json_request(&conn, "GET", "/control/v1/state", None)?;
            let active_models: Vec<Value> = state
                .get("models")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter(|m| {
                            m.get("serving").and_then(Value::as_bool) == Some(true)
                                || m.get("loaded").and_then(Value::as_bool) == Some(true)
                        })
                        .map(|m| json!({
                            "id": m.get("id").and_then(Value::as_str).unwrap_or(""),
                            "displayName": m.get("displayName").or_else(|| m.get("name")).and_then(Value::as_str).unwrap_or(""),
                            "serving": m.get("serving").and_then(Value::as_bool).unwrap_or(false),
                            "loaded": m.get("loaded").and_then(Value::as_bool).unwrap_or(false),
                            "registration": m.get("registration"),
                        }))
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({
                "domain": "darkbloom",
                "securityProfile": eff_profile.as_str(),
                "offlineSessionEnforced": ctx.offline_session_enforced,
                "networkServingAllowed": egress.allowed,
                "egress": egress,
                "daemon": {
                    "pid": conn.pid,
                    "instance": conn.instance,
                    "version": state.get("version").and_then(Value::as_str),
                    "state": state.get("state"),
                    "linked": state.get("linked"),
                    "providerStatus": state.get("providerStatus"),
                    "providerName": state.get("providerName"),
                    "machine": state.get("machine"),
                    "memory": state.get("memory"),
                    "autopilot": state.get("autopilot"),
                    "endpointBaseUrl": state.get("endpoint").and_then(|e| e.get("baseUrl")),
                    "activeModels": active_models,
                    "activity": state.get("activity"),
                    "metrics": state.get("metrics"),
                }
            }))
        }
        "cloak_darkbloom_models" => {
            let only_downloaded = args.get("onlyDownloaded").and_then(Value::as_bool).unwrap_or(false);
            let want_net = args.get("includeNetworkEarnings").and_then(Value::as_bool).unwrap_or(true);
            let state = loopback_json_request(&conn, "GET", "/control/v1/state", None)?;
            let network = if want_net && egress.allowed {
                loopback_json_request(&conn, "GET", "/control/v1/network", None).ok()
            } else {
                None
            };
            let models: Vec<Value> = state
                .get("models")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter(|m| !only_downloaded || m.get("downloaded").and_then(Value::as_bool) == Some(true))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({
                "domain": "darkbloom",
                "networkServingAllowed": egress.allowed,
                "pinBudgetGb": state.get("memory").and_then(|m| m.get("pinBudgetGb")),
                "chip": state.get("machine").and_then(|m| m.get("chip")),
                "count": models.len(),
                "models": models,
                "networkEarnings": network.as_ref().and_then(|n| n.get("model_earnings").or_else(|| n.get("modelEarnings"))),
            }))
        }
        "cloak_darkbloom_hardware" => {
            let include_cooling = args.get("includeCooling").and_then(Value::as_bool).unwrap_or(true);
            let hardware = loopback_json_request(&conn, "GET", "/control/v1/hardware", None)?;
            let cooling = if include_cooling {
                loopback_json_request(&conn, "GET", "/control/v1/cooling", None).ok()
            } else {
                None
            };
            Ok(json!({
                "domain": "darkbloom",
                "hardware": hardware,
                "cooling": cooling,
            }))
        }
        "cloak_darkbloom_earnings" => {
            let window = match args.get("window").and_then(Value::as_str).unwrap_or("7d") {
                "30d" => "insights-month",
                "7d" => "insights-week",
                other => {
                    return Err((400, "invalid_window", format!("Unsupported insights window '{other}' (expected '7d' or '30d').")));
                }
            };
            let include_history = args.get("includeHistory").and_then(Value::as_bool).unwrap_or(false);
            let cloud = loopback_json_request(&conn, "GET", "/control/v1/cloud", None)?;
            let insights = loopback_json_request(&conn, "GET", &format!("/control/v1/{window}"), None).ok();
            let history = if include_history {
                loopback_json_request(&conn, "GET", "/control/v1/request-history", None).ok()
            } else {
                None
            };
            Ok(json!({
                "domain": "darkbloom",
                "window": if window == "insights-month" { "30d" } else { "7d" },
                "cloud": cloud,
                "insights": insights,
                "requestHistory": history,
            }))
        }
        "cloak_darkbloom_switch_model" => {
            let model_raw = args
                .get("model")
                .and_then(Value::as_str)
                .ok_or_else(|| (400, "missing_model", "Field 'model' is required.".into()))?;
            let model = validate_model_id(model_raw)?;
            let state = loopback_json_request(&conn, "GET", "/control/v1/state", None)?;
            let downloaded = is_model_downloaded(&state, &model);
            let dry_run = args.get("dryRun").and_then(Value::as_bool).unwrap_or(false);
            if dry_run {
                return Ok(json!({
                    "domain": "darkbloom",
                    "dryRun": true,
                    "action": "switch",
                    "models": [model],
                    "downloaded": downloaded,
                }));
            }
            if !downloaded {
                let code = if egress.allowed { "model_not_downloaded" } else { "network_gate_blocked" };
                let status = if egress.allowed { 400 } else { 403 };
                return Err((
                    status,
                    code,
                    format!("Model '{model}' is not downloaded on this Mac and cannot be hot-switched."),
                ));
            }
            let action_id = Uuid::new_v4().to_string();
            let ack = loopback_json_request(
                &conn,
                "POST",
                "/control/v1/actions",
                Some(&json!({ "id": action_id, "action": "switch", "models": [model] })),
            )?;
            Ok(json!({
                "domain": "darkbloom",
                "action": "switch",
                "actionId": action_id,
                "model": model,
                "ack": ack,
            }))
        }
        "cloak_darkbloom_autopilot" => {
            let action_raw = args
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| (400, "missing_action", "Field 'action' is required.".into()))?;
            let action_id = Uuid::new_v4().to_string();
            let payload = match action_raw {
                "pause" => json!({ "id": action_id, "action": "autopilot_pause" }),
                "disable" => json!({ "id": action_id, "action": "autopilot_disable" }),
                "resume" => {
                    require_network_serving(ctx, "Resuming Darkbloom Autopilot")?;
                    json!({ "id": action_id, "action": "autopilot_resume" })
                }
                "sync" => {
                    require_network_serving(ctx, "Syncing Darkbloom Autopilot pool")?;
                    json!({ "id": action_id, "action": "autopilot_models" })
                }
                "pin" | "unpin" => {
                    let raw_list = args
                        .get("models")
                        .and_then(Value::as_array)
                        .ok_or_else(|| (400, "missing_models", "Field 'models' (non-empty array) is required for pin/unpin.".into()))?;
                    if raw_list.is_empty() || raw_list.len() > 16 {
                        return Err((400, "invalid_models", "Field 'models' must contain 1..=16 model IDs.".into()));
                    }
                    let mut validated = Vec::with_capacity(raw_list.len());
                    for item in raw_list {
                        let s = item.as_str().ok_or_else(|| (400, "invalid_models", "All model IDs must be strings.".into()))?;
                        validated.push(validate_model_id(s)?);
                    }
                    if action_raw == "pin" && !egress.allowed {
                        let state = loopback_json_request(&conn, "GET", "/control/v1/state", None)?;
                        if let Some(missing) = validated.iter().find(|m| !is_model_downloaded(&state, m)) {
                            return Err((
                                403,
                                "network_gate_blocked",
                                format!("Pinning undownloaded model '{missing}' requires All modes (PrivateCloud) with Offline Session off."),
                            ));
                        }
                    }
                    json!({
                        "id": action_id,
                        "action": if action_raw == "pin" { "autopilot_pin" } else { "autopilot_unpin" },
                        "models": validated,
                    })
                }
                other => {
                    return Err((400, "invalid_action", format!("Unsupported Autopilot action '{other}'.")));
                }
            };
            let ack = loopback_json_request(&conn, "POST", "/control/v1/actions", Some(&payload))?;
            Ok(json!({
                "domain": "darkbloom",
                "action": action_raw,
                "actionId": action_id,
                "ack": ack,
            }))
        }
        _ => Err((404, "unknown_tool", format!("Unknown Darkbloom MCP tool '{name}'."))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    const TEST_TOKEN: &str = "super-secret-bearer-token-999-0123456789abcdef";

    fn write_conn_file(
        home: &Path,
        port: u16,
        token: &str,
        pid: u32,
        #[cfg_attr(not(unix), allow(unused_variables))] mode: u32,
    ) {
        let dir = home.join(".darkbloom").join("desktop");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("connection.json");
        let content = json!({
            "version": 1,
            "port": port,
            "token": token,
            "pid": pid,
            "instance": "inst-test-1"
        });
        std::fs::write(&path, serde_json::to_vec(&content).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    }

    type MockControlResponse = (&'static str, u16, String, Option<fn(&Value) -> bool>);

    fn spawn_mock_control(
        expected_token: &'static str,
        responses: Vec<MockControlResponse>,
    ) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for (expected_prefix, status, raw_body, validator) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                reader.read_line(&mut req_line).unwrap();
                let mut auth_ok = false;
                let mut content_len = 0usize;
                loop {
                    let mut h = String::new();
                    let n = reader.read_line(&mut h).unwrap();
                    if n == 0 || h == "\r\n" {
                        break;
                    }
                    if h.to_ascii_lowercase().starts_with("authorization:")
                        && h.contains(&format!("Bearer {expected_token}"))
                    {
                        auth_ok = true;
                    }
                    if let Some(rest) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_len = rest.trim().parse().unwrap_or(0);
                    }
                }
                let mut req_body_bytes = vec![0u8; content_len];
                if content_len > 0 {
                    let _ = reader.read_exact(&mut req_body_bytes);
                }
                let body_ok = match validator {
                    Some(check) => serde_json::from_slice::<Value>(&req_body_bytes)
                        .map(|v| check(&v))
                        .unwrap_or(false),
                    None => true,
                };
                let (st, encoded) = if !auth_ok {
                    (401, serde_json::to_vec(&json!({"error": "unauthorized"})).unwrap())
                } else if !req_line.contains(expected_prefix) {
                    (404, serde_json::to_vec(&json!({"error": format!("unexpected {req_line}")})).unwrap())
                } else if !body_ok {
                    (400, serde_json::to_vec(&json!({"error": "request body failed validator"})).unwrap())
                } else {
                    (status, raw_body.into_bytes())
                };
                let resp = format!(
                    "HTTP/1.1 {st} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    encoded.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.write_all(&encoded).unwrap();
            }
        });
        port
    }

    fn make_ctx(profile: SecurityProfile, offline: bool, remote: bool) -> DomainMcpCallContext {
        DomainMcpCallContext {
            caller_label: Some("TestAgent".into()),
            is_remote: remote,
            security_profile: Some(profile),
            offline_session_enforced: offline,
            require_tor: None,
            tor_socks_port: None,
            tor_socks_unix_path: None,
            private_terms: Vec::new(),
            private_corpus: Vec::new(),
        }
    }

    #[test]
    fn model_id_validation_rejects_traversal_and_flags() {
        assert!(validate_model_id("qwen/qwen3-8b-mlx").is_ok());
        assert!(validate_model_id("mlx-community/Qwen3.6-27B-4bit:latest").is_ok());
        assert!(validate_model_id("").is_err());
        assert!(validate_model_id("-rf").is_err());
        assert!(validate_model_id("foo/../bar").is_err());
        assert!(validate_model_id("bad model; rm -rf /").is_err());
    }

    #[test]
    fn chunked_decoder_requires_zero_terminator() {
        assert_eq!(decode_chunked_body(b"5\r\nhello\r\n0\r\n\r\n").unwrap(), b"hello");
        assert!(decode_chunked_body(b"5\r\nhello\r\n").is_err());
        assert!(decode_chunked_body(b"").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_world_readable_and_stale_pid_connection_file() {
        let tmp = tempfile::tempdir().unwrap();
        write_conn_file(tmp.path(), 41234, TEST_TOKEN, std::process::id(), 0o644);
        let ctx = make_ctx(SecurityProfile::PrivateCloud, false, false);
        let err = dispatch_darkbloom_mcp_tool(tmp.path(), tmp.path(), "cloak_darkbloom_status", &json!({}), &ctx).unwrap_err();
        assert_eq!(err.0, 403);
        assert_eq!(err.1, "darkbloom_connection_unsafe");
        assert!(!err.2.contains(TEST_TOKEN));

        // Dead PID returns 503 darkbloom_not_running
        write_conn_file(tmp.path(), 41234, TEST_TOKEN, 999_999, 0o600);
        let stale = dispatch_darkbloom_mcp_tool(tmp.path(), tmp.path(), "cloak_darkbloom_status", &json!({}), &ctx).unwrap_err();
        assert_eq!(stale.0, 503);
        assert_eq!(stale.1, "darkbloom_not_running");
    }

    #[test]
    fn blocks_earnings_and_autopilot_resume_even_without_connection_file() {
        let tmp = tempfile::tempdir().unwrap();
        // Deliberately NO connection.json on disk: clearnet gate must fire FIRST with 403.
        for ctx in [
            make_ctx(SecurityProfile::LocalOnly, false, false),
            make_ctx(SecurityProfile::AnonCloud, false, false),
            make_ctx(SecurityProfile::PrivateCloud, true, false),
        ] {
            let e1 = dispatch_darkbloom_mcp_tool(tmp.path(), tmp.path(), "cloak_darkbloom_earnings", &json!({}), &ctx).unwrap_err();
            assert_eq!(e1.0, 403);
            assert_eq!(e1.1, "network_gate_blocked");
            let e2 = dispatch_darkbloom_mcp_tool(tmp.path(), tmp.path(), "cloak_darkbloom_autopilot", &json!({"action": "resume"}), &ctx).unwrap_err();
            assert_eq!(e2.0, 403);
            assert_eq!(e2.1, "network_gate_blocked");
            let e3 = dispatch_darkbloom_mcp_tool(tmp.path(), tmp.path(), "cloak_darkbloom_autopilot", &json!({"action": "sync"}), &ctx).unwrap_err();
            assert_eq!(e3.0, 403);
            assert_eq!(e3.1, "network_gate_blocked");
        }
    }

    #[test]
    fn live_loopback_status_hardware_actions_and_malformed_json_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let state_json = json!({
            "protocol": 1, "version": "0.10.25", "state": "running", "linked": true,
            "providerStatus": "online",
            "endpoint": { "baseUrl": "http://127.0.0.1:41234/v1", "authenticated": true },
            "models": [
                { "id": "qwen3-8b", "displayName": "Qwen3 8B", "serving": true, "loaded": true, "downloaded": true },
                { "id": "qwen3-30b", "displayName": "Qwen3 30B", "serving": false, "loaded": false, "downloaded": false }
            ]
        })
        .to_string();

        fn check_switch_body(v: &Value) -> bool {
            let id_ok = v.get("id").and_then(Value::as_str).is_some_and(|s| Uuid::parse_str(s).is_ok());
            id_ok && v["action"] == "switch" && v["models"] == json!(["qwen3-8b"])
        }
        fn check_pin_body(v: &Value) -> bool {
            let id_ok = v.get("id").and_then(Value::as_str).is_some_and(|s| Uuid::parse_str(s).is_ok());
            id_ok && v["action"] == "autopilot_pin" && v["models"] == json!(["qwen3-8b"])
        }

        let port = spawn_mock_control(
            TEST_TOKEN,
            vec![
                ("GET /control/v1/state", 200, state_json.clone(), None),
                ("GET /control/v1/hardware", 200, json!({
                    "topology": { "chip": "Apple M4 Max", "memory": { "total_gb": 128 } },
                    "sample": { "gpu": { "utilization": 0.42 }, "thermal": { "state": "nominal" } }
                }).to_string(), None),
                ("GET /control/v1/cooling", 200, json!({ "supported": true, "mode": "auto", "temperature": 54.0, "fans": [] }).to_string(), None),
                // Switch downloaded model: GET /state then POST /actions
                ("GET /control/v1/state", 200, state_json.clone(), None),
                ("POST /control/v1/actions", 202, json!({ "id": "op-sw-1", "action": "switch", "state": "running" }).to_string(), Some(check_switch_body)),
                // Switch undownloaded model under LocalOnly: GET /state only -> blocked
                ("GET /control/v1/state", 200, state_json.clone(), None),
                // Pin undownloaded model under LocalOnly: GET /state only -> blocked
                ("GET /control/v1/state", 200, state_json.clone(), None),
                // Pin downloaded model under LocalOnly: GET /state then POST /actions
                ("GET /control/v1/state", 200, state_json.clone(), None),
                ("POST /control/v1/actions", 202, json!({ "id": "op-pin-1", "action": "autopilot_pin", "state": "running" }).to_string(), Some(check_pin_body)),
                // Malformed JSON on 200 OK must return 502 darkbloom_bad_response
                ("GET /control/v1/state", 200, "not-valid-json{{{".to_string(), None),
            ],
        );
        write_conn_file(tmp.path(), port, TEST_TOKEN, std::process::id(), 0o600);
        let ctx = make_ctx(SecurityProfile::LocalOnly, false, false);

        let status = dispatch_darkbloom_mcp_tool(tmp.path(), tmp.path(), "cloak_darkbloom_status", &json!({}), &ctx).unwrap();
        let status_str = serde_json::to_string(&status).unwrap();
        assert!(!status_str.contains(TEST_TOKEN));
        assert_eq!(status["daemon"]["state"], "running");
        assert_eq!(status["daemon"]["version"], "0.10.25");
        assert_eq!(status["daemon"]["instance"], "inst-test-1");
        assert_eq!(status["networkServingAllowed"], false);

        let hw = dispatch_darkbloom_mcp_tool(tmp.path(), tmp.path(), "cloak_darkbloom_hardware", &json!({}), &ctx).unwrap();
        assert_eq!(hw["hardware"]["topology"]["chip"], "Apple M4 Max");
        assert_eq!(hw["cooling"]["temperature"], 54.0);

        let sw = dispatch_darkbloom_mcp_tool(
            tmp.path(),
            tmp.path(),
            "cloak_darkbloom_switch_model",
            &json!({ "model": "qwen3-8b" }),
            &ctx,
        )
        .unwrap();
        assert_eq!(sw["ack"]["id"], "op-sw-1");
        assert!(Uuid::parse_str(sw["actionId"].as_str().unwrap()).is_ok());

        let sw_blocked = dispatch_darkbloom_mcp_tool(
            tmp.path(),
            tmp.path(),
            "cloak_darkbloom_switch_model",
            &json!({ "model": "qwen3-30b" }),
            &ctx,
        )
        .unwrap_err();
        assert_eq!(sw_blocked.0, 403);
        assert_eq!(sw_blocked.1, "network_gate_blocked");

        let pin_blocked = dispatch_darkbloom_mcp_tool(
            tmp.path(),
            tmp.path(),
            "cloak_darkbloom_autopilot",
            &json!({ "action": "pin", "models": ["qwen3-30b"] }),
            &ctx,
        )
        .unwrap_err();
        assert_eq!(pin_blocked.0, 403);
        assert_eq!(pin_blocked.1, "network_gate_blocked");

        let pin_ok = dispatch_darkbloom_mcp_tool(
            tmp.path(),
            tmp.path(),
            "cloak_darkbloom_autopilot",
            &json!({ "action": "pin", "models": ["qwen3-8b"] }),
            &ctx,
        )
        .unwrap();
        assert_eq!(pin_ok["ack"]["id"], "op-pin-1");

        let bad_json = dispatch_darkbloom_mcp_tool(tmp.path(), tmp.path(), "cloak_darkbloom_status", &json!({}), &ctx).unwrap_err();
        assert_eq!(bad_json.0, 502);
        assert_eq!(bad_json.1, "darkbloom_bad_response");
    }

    #[test]
    fn registry_blocks_remote_access_to_darkbloom_tools() {
        let desc = crate::app_platform::domain_mcp_registry()
            .iter()
            .find(|d| d.domain_id == "darkbloom")
            .expect("darkbloom domain registered");
        assert!(!desc.remote_safe);
        assert!(!desc.remote_propose_safe);
        let defs = crate::app_platform::all_domain_mcp_tool_definitions();
        for tool in DARKBLOOM_MCP_READ_TOOLS.iter().chain(DARKBLOOM_MCP_PROPOSE_TOOLS.iter()) {
            assert!(defs.iter().any(|d| d["name"] == *tool), "missing tool def {tool}");
        }
        let tmp = tempfile::tempdir().unwrap();
        let remote_ctx = make_ctx(SecurityProfile::PrivateCloud, false, true);
        let err = crate::app_platform::dispatch_domain_mcp_tool_sync(
            tmp.path(),
            tmp.path(),
            "cloak_darkbloom_status",
            &json!({}),
            &remote_ctx,
        )
        .unwrap_err();
        assert_eq!(err.0, 403);
        assert_eq!(err.1, "remote_mcp_tool_forbidden");
    }
}
