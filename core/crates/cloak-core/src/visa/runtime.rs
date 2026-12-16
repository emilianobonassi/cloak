//! Only the installed, reviewed stdio server may be started. No shell or public MCP proxy.
use super::{Command, Request, invalid, tasks};
use crate::storage::reject_symlink_path;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    sync::watch,
    time::timeout,
};

const VERSION: &str = "5.0.1";
const ENTRY: &str = "dist/mcp-server/index.js";
const ENTRY_SHA: &str = "9fd7aaa759624244bf94b4f4b9f03008b0b26a83c7f04c6de4176fb6e3b3c35b";
const MODERN: &str = "2026-07-28";
const LIMIT: usize = 1024 * 1024;
const TARGET: &str = "https://auth.visacli.sh";
static CANCEL: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::channel(0).0);
static SESSION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// macOS arm64, npm 11.19.0 global install, scripts disabled. Hash schemas with JCS.
const PACKAGE: &str = "da346261879ab580640b0b79010299ebaba13f18540578b661ffdc058ac04baa";
const NODES: &[&str] = &[
    "ebd2d552c7bebde593dd0390530963ad28de56bccde6ce387cdbe55fb0b6fb8e",
    "9bd9754f5300bd7910f280d8e413f13bb1460b30457243aa366d253677e893f3",
];
const SCHEMAS: &[(&str, &str)] = &[
    (
        "status",
        "c77e4c35566956dfb43b129a885e578f7c0ff5c6605730ebfa9582b35d628c71",
    ),
    (
        "connect",
        "e401880fb0fa540dd16562b56dee2c840adccd9ea7fd92bb90b194757a84a625",
    ),
    (
        "read",
        "c78e63b73cf3b988cd986b5a14ba3a57a0f811207eb3954d9e9a3af5031092c6",
    ),
    (
        "discover",
        "ec0e995af7cca395cb00b5e4d83e6ccbcc2b8113aa1b059c4ee40455d9b3dcab",
    ),
    (
        "act",
        "9941df7d5fab14c9a5d11c662cea30af5bc8c81e28315a1bc7c1dd51dc3bda7a",
    ),
];

#[derive(Clone, Debug, Serialize)]
pub struct Inspection {
    pub version: Option<String>,
    pub fingerprint: Option<String>,
    pub ready: bool,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub agent: String,
    pub name: String,
    pub wallet: String,
    pub directory: String,
    pub balance: Option<u64>,
    pub allowance: Option<u64>,
    pub refreshed: i64,
}

#[derive(Default)]
pub(crate) struct Response {
    pub account: Option<Account>,
    pub search: Option<tasks::Search>,
    pub link: Option<String>,
    pub message: Option<String>,
}

struct Installation {
    node: PathBuf,
    entry: PathBuf,
    fingerprint: String,
    node_verified: bool,
}

pub fn epoch() -> u64 {
    *CANCEL.borrow()
}

pub fn stop() {
    CANCEL.send_modify(|epoch| *epoch = epoch.wrapping_add(1));
}

/// Validates a transient Visa owner approval/setup URL (`https://app.visacli.sh/...`).
pub fn valid_handoff_url(raw: &str, agent_connected: bool) -> bool {
    let Ok(url) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    if url.scheme() != "https"
        || url.host_str() != Some("app.visacli.sh")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return false;
    }
    let first = url
        .path_segments()
        .and_then(|mut s| s.next())
        .unwrap_or_default();
    matches!(
        first,
        "connect" | "setup" | "approve" | "approvals" | "agents"
    ) || (!agent_connected && url.path() == "/protected-agent")
}

fn hash_tree(root: &Path, relative: &Path, hasher: &mut Sha256, left: &mut u64) -> io::Result<()> {
    let path = if relative.as_os_str().is_empty() {
        root.to_owned()
    } else {
        root.join(relative)
    };
    let meta = path.symlink_metadata()?;
    if meta.is_dir() {
        let mut names = fs::read_dir(&path)?
            .map(|e| e.map(|f| f.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        names.sort();
        for name in names {
            if name == ".bin" || name == ".env" || name == ".env.local" || name == ".envrc" {
                continue;
            }
            hash_tree(root, &relative.join(name), hasher, left)?;
        }
    } else if meta.is_file() && meta.len() <= *left {
        *left -= meta.len();
        let name = relative.as_os_str().as_encoded_bytes();
        hasher.update((name.len() as u64).to_be_bytes());
        hasher.update(name);
        hasher.update(meta.len().to_be_bytes());
        io::copy(&mut fs::File::open(&path)?, hasher)?;
    } else {
        return Err(invalid(
            "Unexpected package file. Check the Visa CLI installation.",
        ));
    }
    Ok(())
}

fn candidate_prefixes() -> Vec<PathBuf> {
    let mut prefixes = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            prefixes.push(PathBuf::from(local).join("cloak/visa-cli"));
        }
        if let Ok(roaming) = std::env::var("APPDATA") {
            prefixes.push(PathBuf::from(roaming).join("npm"));
        }
        if let Some(home) = crate::storage::user_home_dir() {
            prefixes.push(home.join(".local/share/cloak/visa-cli"));
            prefixes.push(home.join(".npm-global"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = crate::storage::user_home_dir() {
            prefixes.push(home.join(".local/share/cloak/visa-cli"));
            prefixes.push(home.join(".local"));
        }
        prefixes.push(PathBuf::from("/opt/homebrew"));
        prefixes.push(PathBuf::from("/usr/local"));
        #[cfg(target_os = "linux")]
        prefixes.push(PathBuf::from("/usr"));
        if let Some(home) = crate::storage::user_home_dir() {
            prefixes.push(home.join(".npm-global"));
        }
    }
    prefixes
}

fn package_dir_for(prefix: &Path) -> Option<PathBuf> {
    let unix_layout = prefix.join("lib/node_modules/@visa/cli");
    if unix_layout.is_dir() {
        return Some(unix_layout);
    }
    let flat_layout = prefix.join("node_modules/@visa/cli");
    if flat_layout.is_dir() {
        return Some(flat_layout);
    }
    None
}

fn resolve_node_binary(prefix: &Path) -> io::Result<PathBuf> {
    #[cfg(windows)]
    let candidates = [
        prefix.join("node.exe"),
        prefix.join("bin/node.exe"),
        PathBuf::from("C:\\Program Files\\nodejs\\node.exe"),
    ];
    #[cfg(not(windows))]
    let candidates = {
        let mut list = vec![prefix.join("bin/node")];
        if let Some(home) = crate::storage::user_home_dir()
            && prefix == home.join(".local/share/cloak/visa-cli")
        {
            list.push(home.join(".local/bin/node"));
            list.push(PathBuf::from("/opt/homebrew/bin/node"));
            list.push(PathBuf::from("/usr/local/bin/node"));
            list.push(PathBuf::from("/usr/bin/node"));
        }
        list
    };
    for candidate in candidates {
        if let Ok(canon) = candidate.canonicalize()
            && canon.is_file()
        {
            return Ok(canon);
        }
    }
    Err(invalid(
        "Node.js 20.3 or later is required beside Visa CLI.",
    ))
}

fn locate() -> io::Result<Installation> {
    let (prefix, pkg_dir) = candidate_prefixes()
        .into_iter()
        .find_map(|p| package_dir_for(&p).map(|dir| (p, dir)))
        .ok_or_else(|| {
            invalid("Visa CLI was not found. Follow the installation guide, then check again.")
        })?;
    let root = pkg_dir.canonicalize()?;
    let node = resolve_node_binary(&prefix)?;
    let manifest = root.join("package.json");
    let meta = manifest.symlink_metadata()?;
    if !meta.is_file() || meta.len() > LIMIT as u64 || !node.is_file() {
        return Err(invalid("Could not verify Node.js and the Visa package."));
    }
    let manifest: Value = serde_json::from_reader(fs::File::open(manifest)?)?;
    if manifest["name"] != "@visa/cli" || manifest["version"] != VERSION {
        return Err(invalid(
            "This Visa CLI version has not been reviewed for Cloak.",
        ));
    }
    let entry = root.join(ENTRY);
    let meta = entry.symlink_metadata()?;
    if !meta.is_file()
        || meta.len() > 16 * 1024 * 1024
        || format!("{:x}", Sha256::digest(fs::read(&entry)?)) != ENTRY_SHA
    {
        return Err(invalid(
            "The Visa server does not match the published package.",
        ));
    }
    let mut digest = Sha256::new();
    let mut left = 512 * 1024 * 1024;
    let node_verified = node.metadata()?.len() <= left
        && NODES.contains(&hex::encode(Sha256::digest(fs::read(&node)?)).as_str());
    hash_tree(&root, Path::new(""), &mut digest, &mut left)?;
    Ok(Installation {
        node,
        entry,
        fingerprint: format!("{:x}", digest.finalize()),
        node_verified,
    })
}

pub fn inspect() -> Inspection {
    match locate() {
        Ok(install) => {
            let macos_arm64 = cfg!(all(target_os = "macos", target_arch = "aarch64"));
            let ready = macos_arm64 && install.node_verified && install.fingerprint == PACKAGE;
            let detail = if ready {
                "Installation files match. Connect to verify your agent."
            } else if !macos_arm64 {
                "Visa CLI 5.0.1 entry verified. Live Visa CLI launch is currently pinned for Apple silicon Macs; local drafts, review checks, and agent proposals remain available on this device."
            } else if !install.node_verified {
                "Use the reviewed Apple silicon Node.js 26.8.1 or Homebrew 25.8.0 installation."
            } else {
                "Visa CLI found. This Node and dependency combination has not been verified for Cloak."
            };
            Inspection {
                version: Some(VERSION.into()),
                fingerprint: Some(install.fingerprint),
                ready,
                detail: detail.into(),
            }
        }
        Err(error) => Inspection {
            version: None,
            fingerprint: None,
            ready: false,
            detail: if error.kind() == io::ErrorKind::Other {
                error.to_string()
            } else {
                "Could not verify the local installation. Check its files and permissions.".into()
            },
        },
    }
}

pub(crate) fn protocol_error() -> io::Error {
    invalid("Visa returned an unrecognized response. No request was retried.")
}

pub(crate) struct Client<'a> {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
    tools: BTreeMap<String, String>,
    allowed: &'a dyn Fn() -> bool,
}

impl Client<'_> {
    async fn rpc(&mut self, method: &str, mut params: Value) -> io::Result<Value> {
        if !(self.allowed)() {
            return Err(invalid("Connection settings changed."));
        }
        self.next += 1;

        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": MODERN,
            "io.modelcontextprotocol/clientInfo": {"name": "Cloak", "version": "1"},
            "io.modelcontextprotocol/clientCapabilities": {}
        });
        let frame = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
            "id": self.next
        });
        let mut bytes = serde_json::to_vec(&frame)?;
        // At most 8 MiB of staged bytes plus base64 framing. Replies stay capped at 1 MiB.
        if bytes.len() >= 12 * LIMIT {
            return Err(protocol_error());
        }
        bytes.push(b'\n');
        self.input.write_all(&bytes).await?;
        loop {
            let mut line = Vec::new();
            (&mut self.output)
                .take(LIMIT as u64)
                .read_until(b'\n', &mut line)
                .await?;
            if line.last() != Some(&b'\n') {
                return Err(protocol_error());
            }
            let reply: Value = serde_json::from_slice(&line)?;
            if reply["jsonrpc"] != "2.0" {
                return Err(protocol_error());
            }
            if let Some(name) = reply["method"].as_str() {
                if reply.get("id").is_some()
                    || !name.starts_with("notifications/")
                    || name == "notifications/tools/list_changed"
                {
                    return Err(protocol_error());
                }
                continue;
            }
            if reply["id"] != self.next {
                return Err(protocol_error());
            }
            if reply.get("error").is_some() {
                return Err(protocol_error());
            }
            return reply.get("result").cloned().ok_or_else(protocol_error);
        }
    }

    async fn negotiate(&mut self) -> io::Result<()> {
        let discovery = self.rpc("server/discover", json!({})).await?;
        if !discovery.is_object()
            || !discovery["supportedVersions"]
                .as_array()
                .is_some_and(|versions| versions.iter().any(|v| v == MODERN))
        {
            return Err(protocol_error());
        }
        let mut params = json!({});
        for _ in 0..8 {
            let page = self.rpc("tools/list", params).await?;
            for tool in page["tools"].as_array().ok_or_else(protocol_error)? {
                let name = tool["name"].as_str().ok_or_else(protocol_error)?;
                let schemas = (&tool["inputSchema"], &tool["outputSchema"]);
                let hash = format!(
                    "{:x}",
                    Sha256::digest(
                        crate::jcs::canonical_jcs_bytes(&schemas).map_err(|_| protocol_error())?
                    )
                );
                if self.tools.insert(name.into(), hash).is_some() {
                    return Err(protocol_error());
                }
            }
            let Some(cursor) = page["nextCursor"].as_str() else {
                return Ok(());
            };
            params = json!({"cursor": cursor});
        }
        Err(protocol_error())
    }

    pub(crate) async fn tool(&mut self, name: &str, args: Value) -> io::Result<Value> {
        if !SCHEMAS
            .iter()
            .any(|(tool, hash)| *tool == name && self.tools.get(name).is_some_and(|v| v == hash))
        {
            return Err(invalid("This Visa tool has changed or is unavailable."));
        }
        let response = self
            .rpc("tools/call", json!({"name": name, "arguments": args}))
            .await?;
        let data = &response["structuredContent"];
        if matches!(name, "status" | "act")
            && args
                .get("idempotency_key")
                .or(args.get("operation"))
                .is_some()
            && data["code"] == "owner_declined"
            && data["next"] == "stop"
        {
            return Ok(data.clone());
        }
        if response["isError"] == true
            || data["ok"] == false
            || data.get("code").is_some()
            || data.get("error").is_some()
        {
            return Err(invalid(match data["code"].as_str().unwrap_or("") {
                "owner_declined" => "You declined the request in Visa.",
                "agent_inactive" | "setup_required" => {
                    "Check your original agent in Visa before continuing."
                }
                "expired" => "The Visa request expired. Check its status.",
                "over_max" | "wallet_funds_insufficient" => {
                    "Visa requires a fee. Cloak only submits free entries."
                }
                "rate_limited" => "Visa is limiting requests. Try again later.",
                "local_keystore" => "Visa could not access the system keychain.",
                _ => "Visa could not complete this step. Check its status before continuing.",
            }));
        }
        if !data["next"].is_string() || !data["turn"].is_string() {
            return Err(protocol_error());
        }
        Ok(data.clone())
    }
}

// The owner link is transient. Do not persist it in a draft, journal or diagnostic.
pub(crate) fn owner_link(data: &Value) -> Option<String> {
    [
        "/approval_url",
        "/setup_url",
        "/owner_url",
        "/owner/url",
        "/setup/owner_url",
        "/connect_url",
        "/approval/url",
        "/connection/url",
        "/setup/url",
        "/connection/approval_url",
        "/waiting_on/approval_url",
        "/waiting_on/url",
        "/url",
    ]
    .iter()
    .find_map(|key| data.pointer(key)?.as_str().map(str::to_owned))
}

fn account(data: &Value, prior: Option<&Account>) -> io::Result<Account> {
    let agent = &data["agent"];
    let id = agent["id"]
        .as_str()
        .or(agent["agent_id"].as_str())
        .or(agent["tap_agent_id"].as_str())
        .ok_or_else(protocol_error)?;
    let context = &data["wallet_context"];
    let wallet = match context["chain_id"].as_u64() {
        Some(4217) => context["account_address"].as_str(),
        _ => None,
    }
    .unwrap_or_default();
    let micros = |key: &str| {
        data["money"][key]
            .as_str()
            .and_then(|v| v.parse::<u64>().ok())
    };
    if data["connected"] != true
        || id.is_empty()
        || id.len() > 128
        || agent["lifecycle"]
            .as_str()
            .is_some_and(|state| state != "active")
        || prior.is_some_and(|b| b.agent != id || b.wallet != wallet)
    {
        return Err(invalid(
            "Could not verify the original Visa agent and wallet.",
        ));
    }
    Ok(Account {
        agent: id.into(),
        name: agent["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(id)
            .into(),
        wallet: wallet.into(),
        directory: agent["directory"]
            .as_str()
            .or(agent["directory_origin"].as_str())
            .map(str::to_owned)
            .or_else(|| {
                agent["tap_agent_id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .map(|id| format!("ID {id} · Environment unverified"))
            })
            .unwrap_or_else(|| "Unverified".into()),
        balance: micros("balance_micros"),
        allowance: micros("authorization_remaining_micros"),
        refreshed: chrono::Utc::now().timestamp(),
    })
}

pub(crate) async fn read(
    data_dir: &Path,
    request: &Request,
    binding: Option<&Account>,
    query: &str,
    allowed: &dyn Fn() -> bool,
) -> io::Result<Response> {
    let command = &request.command;
    let current = || allowed() && request.epoch == Some(epoch());
    let allowed = &current;
    let mut cancel = CANCEL.subscribe();
    let _session = SESSION
        .try_lock()
        .map_err(|_| invalid("Another Visa request is still active."))?;
    let install = locate()?;
    if !cfg!(all(target_os = "macos", target_arch = "aarch64"))
        || !install.node_verified
        || install.fingerprint != PACKAGE
    {
        return Err(invalid(
            "This Visa CLI installation has not been verified for live launch on this device.",
        ));
    }
    if !allowed()
        || cancel.has_changed().unwrap_or(true)
        || (binding.is_none() && *command != Command::Connect)
    {
        return Err(invalid("Review the connection before continuing."));
    }
    let home = data_dir.join("visa/runtime");
    reject_symlink_path(&home)?;
    crate::storage::make_owner_only_dir(&home)?;
    let mut cmd = tokio::process::Command::new(install.node);
    cmd.arg(install.entry)
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .env("VISA_CLI_HOME", home.join("visa"))
        .env("VISA_CLI_RUNTIME", "Cloak")
        .env("VISA_SUPPRESS_BROWSER", "1")
        .env("VISA_RUNTIME_CUSTODY_PROFILE", "os")
        .env("VISA_AUTO_UPDATE", "off")
        .env("VISA_TEMPO_NETWORK", "mainnet")
        .env("VISA_AUTH_URL", TARGET)
        .env("VISA_CLI_NO_CRASH_REPORTS", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(not(windows))]
    cmd.env("PATH", "/usr/bin:/bin");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;
    let mut client = Client {
        input: child.stdin.take().ok_or_else(protocol_error)?,
        output: BufReader::new(child.stdout.take().ok_or_else(protocol_error)?),
        next: 0,
        tools: BTreeMap::new(),
        allowed,
    };
    let call = async {
        client.negotiate().await?;
        // Confined to Cloak's own HOME; never query a default agent in the owner's CLI.
        let args = binding
            .map(|b| json!({"agent": b.agent}))
            .unwrap_or_else(|| json!({}));
        let mut status = client.tool("status", args.clone()).await?;
        if *command == Command::Connect && binding.is_none() && status["connected"] != true {
            if status["turn"] == "owner" {
                return Ok(Response {
                    link: owner_link(&status),
                    message: Some(
                        "Finish the existing setup in Visa, then choose Continue setup.".into(),
                    ),
                    ..Response::default()
                });
            }
            if status["next"] != "connect" && status["next"] != "call_again" {
                return Err(invalid(
                    match status.pointer("/setup/reason").and_then(Value::as_str) {
                        Some("expired") => "Setup expired. Open Visa to restart setup.",
                        Some("declined") => "Setup was declined in Visa. No new request was sent.",
                        _ => "Check the pending setup in Visa.",
                    },
                ));
            }
            let setup = client.tool("connect", json!({})).await?;
            if setup["state"] != "connected"
                && (setup["turn"] == "owner" || setup["next"] == "call_again")
            {
                let link = owner_link(&setup);
                let message = if link.is_some() {
                    "Review Cloak in Visa. After approval, return here and choose Continue setup."
                } else {
                    "Visa is still waiting. Check your Visa Console, then choose Continue setup."
                };
                return Ok(Response {
                    link,
                    message: Some(message.into()),
                    ..Response::default()
                });
            }
            status = client.tool("status", args).await?;
        }
        let mut active = account(&status, binding)?;
        if binding.is_none() {
            let verified = client
                .tool("status", json!({"agent": active.agent}))
                .await?;
            active = account(&verified, Some(&active))?;
        }
        let mut result = Response::default();
        match command {
            Command::Find | Command::IncludeAll => {
                result.search = Some(
                    tasks::find(
                        &mut client,
                        &active.agent,
                        query,
                        *command == Command::IncludeAll,
                    )
                    .await?,
                );
            }
            Command::Submit | Command::Check => {
                result = tasks::worker(data_dir, &mut client, request, &active, allowed).await?;
            }
            _ => {}
        }
        result.account = Some(active);
        Ok(result)
    };
    let result = tokio::select! {
        _ = cancel.changed() => Err(invalid("Visa stopped. Check status before continuing.")),
        outcome = timeout(Duration::from_secs(30), call) => outcome.unwrap_or_else(|_| {
            Err(invalid("Visa did not respond. Check status before continuing."))
        }),
    };
    drop(client);
    if timeout(Duration::from_millis(300), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_handoff_url_enforces_origin_and_paths() {
        assert!(valid_handoff_url(
            "https://app.visacli.sh/connect/abc",
            false
        ));
        assert!(valid_handoff_url(
            "https://app.visacli.sh/approve/op-1",
            true
        ));
        assert!(valid_handoff_url(
            "https://app.visacli.sh/protected-agent",
            false
        ));
        assert!(!valid_handoff_url(
            "https://app.visacli.sh/protected-agent",
            true
        ));
        assert!(!valid_handoff_url(
            "http://app.visacli.sh/connect/abc",
            false
        ));
        assert!(!valid_handoff_url(
            "https://evil.example/connect/abc",
            false
        ));
        assert!(!valid_handoff_url(
            "https://user@app.visacli.sh/connect/abc",
            false
        ));
        assert!(!valid_handoff_url(
            "https://app.visacli.sh:8443/connect/abc",
            false
        ));
        assert!(!valid_handoff_url("https://app.visacli.sh/wallet", true));
    }

    #[test]
    fn epoch_advances_monotonically_on_stop() {
        let before = epoch();
        stop();
        assert_eq!(epoch(), before.wrapping_add(1));
    }

    #[test]
    fn account_validation_rejects_mismatch_and_inactive() {
        let valid = json!({
            "connected": true,
            "agent": {
                "id": "agent-1",
                "name": "Cloak Worker",
                "lifecycle": "active",
                "directory": "production"
            },
            "wallet_context": {
                "chain_id": 4217,
                "account_address": "0x1111111111111111111111111111111111111111"
            },
            "money": {
                "balance_micros": "1500000",
                "authorization_remaining_micros": "0"
            }
        });
        let first = account(&valid, None).unwrap();
        assert_eq!(first.balance, Some(1_500_000));
        assert_eq!(first.directory, "production");

        let mut drifted = valid.clone();
        drifted["agent"]["id"] = json!("agent-2");
        assert!(account(&drifted, Some(&first)).is_err());

        let mut paused = valid;
        paused["agent"]["lifecycle"] = json!("paused");
        assert!(account(&paused, None).is_err());
    }
}
