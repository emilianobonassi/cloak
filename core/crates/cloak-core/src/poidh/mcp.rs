//! Strictly read-only `cloak_poidh_*` MCP tools (zero signing, zero transactions, zero uploads).

use std::path::Path;

use serde_json::{Value, json};

use crate::app_platform::{EgressTransport, evaluate_egress_policy_with_proxy};
use crate::poidh::{
    PoidhCanonicalId, PoidhError, PoidhExpectedSnapshot, PoidhNetwork, PoidhRpcPolicy,
    poidh_v3_contract_registry, preflight_proof_file, query_pending_withdrawals,
    validate_proof_url, verify_bounty_on_chain,
};
use crate::security_profile::SecurityProfile;

pub const REMOTE_MCP_POIDH_READ_TOOLS: &[&str] = &[
    "cloak_poidh_status",
    "cloak_poidh_verify_bounty",
    "cloak_poidh_pending_withdrawals",
    "cloak_poidh_preflight_proof",
];

#[derive(Debug, Clone)]
pub struct PoidhMcpContext<'a> {
    pub is_remote: bool,
    pub security_profile: SecurityProfile,
    pub offline: bool,
    pub prefer_tor: bool,
    pub tor_socks_proxy: Option<&'a str>,
    pub private_terms: &'a [String],
    pub private_corpus: &'a [(String, String)],
}

pub fn poidh_mcp_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "cloak_poidh_status",
            "description": "Return POIDH v3 contract registry (Ethereum, Base, Arbitrum) and live Cloak egress readiness (strictly read-only; no signing or submission).",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "cloak_poidh_verify_bounty",
            "description": "Verify a canonical POIDH v3 bounty URL (https://poidh.xyz/(mainnet|base|arbitrum)/bounty/<id>) directly against on-chain v3 contract state via eth_call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Canonical POIDH v3 bounty URL." },
                    "expectedIssuer": { "type": "string", "description": "Optional indexed issuer 0x address to cross-check." },
                    "expectedAmountWei": { "type": "string", "description": "Optional indexed wei reward string to cross-check." },
                    "expectedStage": { "type": "string", "description": "Optional indexed stage (open, voting, accepted, canceled, completed) to cross-check." }
                },
                "required": ["url"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "cloak_poidh_pending_withdrawals",
            "description": "Read pull-payment pendingWithdrawals(address) balance on a POIDH v3 contract (strictly read-only; never signs or withdraws).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "network": { "type": "string", "enum": ["ethereum", "base", "arbitrum"] },
                    "address": { "type": "string", "description": "0x EVM address to inspect." }
                },
                "required": ["network", "address"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "cloak_poidh_preflight_proof",
            "description": "Run local EXIF/metadata scrubbing and secret/PII disclosure preflight on a local proof file or validate a proof URI (https:// or ipfs://). Never uploads files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "proofUrl": { "type": "string", "description": "Optional proof URI to validate against https:// or ipfs:// allowlist." },
                    "filePath": { "type": "string", "description": "Optional local file path to inspect (local callers only; refused over Remote MCP Bridge)." }
                },
                "additionalProperties": false
            }
        }),
    ]
}

fn map_poidh_err(err: PoidhError) -> (u16, &'static str, String) {
    let status = match err {
        PoidhError::Blocked(_) | PoidhError::UnsafePath(_) => 403,
        PoidhError::RpcUnavailable(_) => 502,
        _ => 400,
    };
    (status, err.code(), err.to_string())
}

pub async fn dispatch_poidh_mcp_tool(
    name: &str,
    args: &Value,
    ctx: &PoidhMcpContext<'_>,
) -> Result<Value, (u16, &'static str, String)> {
    let policy = PoidhRpcPolicy {
        profile: ctx.security_profile,
        offline: ctx.offline,
        prefer_tor: ctx.prefer_tor,
        tor_socks_proxy: ctx.tor_socks_proxy.map(str::to_string),
        rpc_url_override: None,
        allow_loopback_rpc_for_test: false,
    };
    match name {
        "cloak_poidh_status" => {
            let egress = evaluate_egress_policy_with_proxy(
                ctx.security_profile,
                ctx.offline,
                ctx.prefer_tor,
                ctx.tor_socks_proxy,
                EgressTransport::HttpsTorCapable,
            );
            Ok(json!({
                "readOnly": true,
                "canSign": false,
                "canSubmit": false,
                "egress": egress,
                "contracts": poidh_v3_contract_registry(),
            }))
        }
        "cloak_poidh_verify_bounty" => {
            let raw_url = args
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| (400, "invalid_argument", "url is required".into()))?;
            let id = PoidhCanonicalId::parse_link(raw_url).map_err(map_poidh_err)?;
            let expected = PoidhExpectedSnapshot {
                issuer: args.get("expectedIssuer").and_then(Value::as_str).map(str::to_string),
                amount_wei: args.get("expectedAmountWei").and_then(Value::as_str).map(str::to_string),
                stage: args.get("expectedStage").and_then(Value::as_str).map(str::to_string),
            };
            let has_expected = expected.issuer.is_some()
                || expected.amount_wei.is_some()
                || expected.stage.is_some();
            let res = verify_bounty_on_chain(
                &id,
                has_expected.then_some(&expected),
                &policy,
            )
            .await
            .map_err(map_poidh_err)?;
            serde_json::to_value(res).map_err(|e| (500, "serialize_error", e.to_string()))
        }
        "cloak_poidh_pending_withdrawals" => {
            let net_raw = args
                .get("network")
                .and_then(Value::as_str)
                .ok_or_else(|| (400, "invalid_argument", "network is required".into()))?;
            let addr = args
                .get("address")
                .and_then(Value::as_str)
                .ok_or_else(|| (400, "invalid_argument", "address is required".into()))?;
            let network = PoidhNetwork::parse_slug(net_raw).map_err(map_poidh_err)?;
            let res = query_pending_withdrawals(network, addr, &policy)
                .await
                .map_err(map_poidh_err)?;
            serde_json::to_value(res).map_err(|e| (500, "serialize_error", e.to_string()))
        }
        "cloak_poidh_preflight_proof" => {
            let proof_url = args.get("proofUrl").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            let file_path = args.get("filePath").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            if proof_url.is_none() && file_path.is_none() {
                return Err((400, "invalid_argument", "Provide proofUrl and/or filePath.".into()));
            }
            if ctx.is_remote && file_path.is_some() {
                return Err((
                    403,
                    "remote_host_path_forbidden",
                    "Reading local host proof files by path is not permitted over Remote MCP Bridge.".into(),
                ));
            }
            let url_report = match proof_url {
                Some(u) => Some(validate_proof_url(u).map_err(map_poidh_err)?),
                None => None,
            };
            let file_report = match file_path {
                Some(p) => Some(
                    preflight_proof_file(Path::new(p), ctx.private_terms, ctx.private_corpus, None)
                        .map_err(map_poidh_err)?,
                ),
                None => None,
            };
            Ok(json!({
                "urlReport": url_report,
                "fileReport": file_report,
                "uploaded": false,
            }))
        }
        _ => Err((404, "unknown_tool", format!("Unknown POIDH MCP tool '{name}'."))),
    }
}
