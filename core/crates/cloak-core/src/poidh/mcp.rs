//! Supervised `cloak_poidh_*` Local Context MCP tools.
//!
//! Security boundary:
//! - 7 read-only tools (`REMOTE_MCP_POIDH_READ_TOOLS`) cover discovery, on-chain verification,
//!   claim inspection, account activity, pending withdrawals, and local proof preflight.
//! - 1 local-only proposal tool (`cloak_poidh_propose_tx`) prepares and simulates an unsigned
//!   POIDH v3 transaction into `data_dir/poidh/ops.json` for Personal Agent Home / foreground
//!   human Touch ID approval.
//! - Zero autonomous signing, zero broadcasting, zero remote proposals (`NoMcpAutoSigning`).

use std::path::Path;

use serde_json::{Value, json};

use crate::poidh::{
    PoidhCanonicalId, PoidhError, PoidhExpectedSnapshot, PoidhFeedFilter, PoidhFeedSort,
    PoidhNetwork, PoidhPrepareTxRequest, PoidhRpcPolicy, PoidhTxAction, evaluate_poidh_egress,
    fetch_poidh_account, fetch_poidh_bounties_feed, fetch_poidh_bounty_detail,
    poidh_v3_contract_registry, poidh_wallet_status, preflight_proof_file,
    prepare_poidh_tx_proposal, query_bounty_claims_on_chain, query_pending_withdrawals,
    validate_proof_url, verify_bounty_on_chain,
};
use crate::security_profile::SecurityProfile;

pub const REMOTE_MCP_POIDH_READ_TOOLS: &[&str] = &[
    "cloak_poidh_status",
    "cloak_poidh_list_bounties",
    "cloak_poidh_verify_bounty",
    "cloak_poidh_list_claims",
    "cloak_poidh_account_summary",
    "cloak_poidh_pending_withdrawals",
    "cloak_poidh_preflight_proof",
];

pub const REMOTE_MCP_POIDH_PROPOSE_TOOLS: &[&str] = &["cloak_poidh_propose_tx"];

#[derive(Debug, Clone)]
pub struct PoidhMcpContext<'a> {
    pub data_dir: &'a Path,
    pub is_remote: bool,
    pub security_profile: SecurityProfile,
    pub offline: bool,
    pub prefer_tor: bool,
    pub tor_socks_proxy: Option<&'a str>,
    pub private_terms: &'a [String],
    pub private_corpus: &'a [(String, String)],
    pub app_name: Option<&'a str>,
    pub policy_epoch: u64,
}

pub fn poidh_mcp_tool_definitions() -> Vec<Value> {
    use crate::app_platform::mcp_tool_def as td;
    vec![
        td(
            "cloak_poidh_status",
            "Return POIDH v3 contract registry (Ethereum, Base, Arbitrum), configured POIDH Work Wallet address (if any), and live Cloak egress readiness (read-only; no signing).",
            json!({}),
            &[],
            true,
        ),
        td(
            "cloak_poidh_list_bounties",
            "Discover and filter live POIDH v3 open bounties across Ethereum, Base, and Arbitrum (read-only; rejects retired Degen and legacy v2).",
            json!({
                "query": { "type": "string", "description": "Optional text filter across title, requirements, and album." },
                "network": { "type": "string", "enum": ["ethereum", "base", "arbitrum"] },
                "soloOnly": { "type": "boolean" },
                "openOnly": { "type": "boolean" },
                "zeroClaimsOnly": { "type": "boolean", "description": "Filter to bounties with zero competing claims." },
                "sort": { "type": "string", "enum": ["newest", "highestReward", "zeroClaimsFirst"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100 },
                "cursor": { "type": "string" }
            }),
            &[],
            true,
        ),
        td(
            "cloak_poidh_verify_bounty",
            "Verify a canonical POIDH v3 bounty URL (https://poidh.xyz/(mainnet|base|arbitrum)/bounty/<id>) against on-chain v3 contract state via eth_call.",
            json!({
                "url": { "type": "string", "description": "Canonical POIDH v3 bounty URL." },
                "expectedIssuer": { "type": "string", "description": "Optional indexed issuer 0x address." },
                "expectedAmountWei": { "type": "string", "description": "Optional indexed wei reward string." },
                "expectedStage": { "type": "string", "description": "Optional indexed stage (open, voting, accepted, canceled, completed)." }
            }),
            &["url"],
            true,
        ),
        td(
            "cloak_poidh_list_claims",
            "Inspect claims (both indexed proof URIs/identities and authoritative on-chain v3 claims) for a canonical POIDH v3 bounty URL (read-only).",
            json!({
                "url": { "type": "string", "description": "Canonical POIDH v3 bounty URL." },
                "offset": { "type": "integer", "minimum": 0, "description": "Optional on-chain pagination offset (default 0)." }
            }),
            &["url"],
            true,
        ),
        td(
            "cloak_poidh_account_summary",
            "Inspect a public POIDH account profile (bounties created, claims submitted/won, NFTs, score) and optional pending withdrawals (read-only). Defaults to the local POIDH Work Wallet address if omitted.",
            json!({
                "address": { "type": "string", "description": "Optional 0x EVM address (defaults to configured POIDH Work Wallet)." }
            }),
            &[],
            true,
        ),
        td(
            "cloak_poidh_pending_withdrawals",
            "Read pull-payment pendingWithdrawals(address) on a POIDH v3 contract (strictly read-only; never signs or withdraws).",
            json!({
                "network": { "type": "string", "enum": ["ethereum", "base", "arbitrum"] },
                "address": { "type": "string", "description": "0x EVM address to inspect." }
            }),
            &["network", "address"],
            true,
        ),
        td(
            "cloak_poidh_preflight_proof",
            "Run local EXIF/metadata scrubbing and secret/PII disclosure preflight on a local proof file or validate a proof URI (https:// or ipfs://). Never uploads.",
            json!({
                "proofUrl": { "type": "string", "description": "Optional proof URI to validate (https:// or ipfs://)." },
                "filePath": { "type": "string", "description": "Optional local proof file path (local callers only; blocked remotely)." }
            }),
            &[],
            true,
        ),
        td(
            "cloak_poidh_propose_tx",
            "Prepare and simulate an unsigned POIDH v3 transaction proposal into Cloak's Personal Agent Home Proposals Inbox for human review and Touch ID approval. Never signs or broadcasts.",
            json!({
                "action": {
                    "type": "object",
                    "description": "Tagged POIDH v3 action object (e.g. { kind: 'createClaim', bountyUrl, name, description, proofUrl } or { kind: 'voteClaim', bountyUrl, voteYes })."
                },
                "rationale": {
                    "type": "string",
                    "description": "Concise human-readable reason shown in Cloak's approval inbox (1-500 chars)."
                },
                "proposedBy": {
                    "type": "string",
                    "description": "Optional agent label shown to the user."
                }
            }),
            &["action", "rationale"],
            false,
        ),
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
    fn to_json<T: serde::Serialize>(v: T) -> Result<Value, (u16, &'static str, String)> {
        serde_json::to_value(v).map_err(|e| (500, "serialize_error", e.to_string()))
    }
    let opt = |k: &str| args.get(k).and_then(Value::as_str);
    let opt_trimmed = |k: &str| opt(k).map(str::trim).filter(|s| !s.is_empty());
    let req = |k: &str| opt(k).ok_or_else(|| (400u16, "invalid_argument", format!("{k} is required")));
    let flag = |k: &str| args.get(k).and_then(Value::as_bool).unwrap_or(false);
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
            let wallet = poidh_wallet_status(ctx.data_dir);
            Ok(json!({
                "readOnly": true, "canSign": false, "canSubmit": false,
                "walletConfigured": wallet.configured, "walletAddress": wallet.wallet_address,
                "egress": evaluate_poidh_egress(ctx.security_profile, ctx.offline, ctx.prefer_tor, ctx.tor_socks_proxy),
                "contracts": poidh_v3_contract_registry(),
            }))
        }
        "cloak_poidh_list_bounties" => {
            let network = opt_trimmed("network")
                .map(|raw| PoidhNetwork::parse_slug(raw).map_err(map_poidh_err))
                .transpose()?;
            let sort = match opt("sort").unwrap_or("newest") {
                "highestReward" => PoidhFeedSort::HighestReward,
                "zeroClaimsFirst" => PoidhFeedSort::ZeroClaimsFirst,
                _ => PoidhFeedSort::Newest,
            };
            let filter = PoidhFeedFilter {
                query: opt("query").map(str::to_string), network,
                solo_only: flag("soloOnly"), open_only: flag("openOnly"), zero_claims_only: flag("zeroClaimsOnly"),
                sort, limit: args.get("limit").and_then(Value::as_u64).map(|n| (n as usize).clamp(1, 100)),
                cursor: opt("cursor").map(str::to_string), base_url_override: None,
            };
            to_json(fetch_poidh_bounties_feed(&filter, &policy).await.map_err(map_poidh_err)?)
        }
        "cloak_poidh_verify_bounty" => {
            let id = PoidhCanonicalId::parse_link(req("url")?).map_err(map_poidh_err)?;
            let expected = PoidhExpectedSnapshot {
                issuer: opt("expectedIssuer").map(str::to_string),
                amount_wei: opt("expectedAmountWei").map(str::to_string),
                stage: opt("expectedStage").map(str::to_string),
            };
            let has_expected = expected.issuer.is_some() || expected.amount_wei.is_some() || expected.stage.is_some();
            to_json(verify_bounty_on_chain(&id, has_expected.then_some(&expected), &policy).await.map_err(map_poidh_err)?)
        }
        "cloak_poidh_list_claims" => {
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0);
            let id = PoidhCanonicalId::parse_link(req("url")?).map_err(map_poidh_err)?;
            let on_chain_claims = query_bounty_claims_on_chain(&id, offset, &policy).await.map_err(map_poidh_err)?;
            let indexed_claims = fetch_poidh_bounty_detail(&id, None, &policy)
                .await
                .ok()
                .and_then(|(v, _)| v.get("claims").cloned())
                .unwrap_or_else(|| json!([]));
            Ok(json!({
                "bountyUrl": id.canonical_url, "network": id.network, "contractId": id.contract_id,
                "offset": offset, "onChainClaims": on_chain_claims, "indexedClaims": indexed_claims, "readOnly": true,
            }))
        }
        "cloak_poidh_account_summary" => {
            let addr = opt_trimmed("address")
                .map(str::to_string)
                .or_else(|| poidh_wallet_status(ctx.data_dir).wallet_address)
                .ok_or_else(|| (
                    400, "invalid_argument",
                    "Provide an 0x address or create a POIDH Work Wallet in Cloak first.".into(),
                ))?;
            let (account, verified_via_tor) = fetch_poidh_account(&addr, None, &policy).await.map_err(map_poidh_err)?;
            Ok(json!({
                "address": addr, "verifiedViaTor": verified_via_tor, "account": account, "readOnly": true,
            }))
        }
        "cloak_poidh_pending_withdrawals" => {
            let network = PoidhNetwork::parse_slug(req("network")?).map_err(map_poidh_err)?;
            to_json(query_pending_withdrawals(network, req("address")?, &policy).await.map_err(map_poidh_err)?)
        }
        "cloak_poidh_preflight_proof" => {
            let (proof_url, file_path) = (opt_trimmed("proofUrl"), opt_trimmed("filePath"));
            if proof_url.is_none() && file_path.is_none() {
                return Err((400, "invalid_argument", "Provide proofUrl and/or filePath.".into()));
            }
            if ctx.is_remote && file_path.is_some() {
                return Err((
                    403, "remote_host_path_forbidden",
                    "Reading local host proof files by path is not permitted over Remote MCP Bridge.".into(),
                ));
            }
            let url_report = proof_url.map(|u| validate_proof_url(u).map_err(map_poidh_err)).transpose()?;
            let file_report = file_path
                .map(|p| {
                    preflight_proof_file(ctx.data_dir, Path::new(p), ctx.private_terms, ctx.private_corpus, None)
                        .map_err(map_poidh_err)
                })
                .transpose()?;
            Ok(json!({ "urlReport": url_report, "fileReport": file_report, "uploaded": false }))
        }
        "cloak_poidh_propose_tx" => {
            if ctx.is_remote {
                return Err((
                    403, "remote_propose_forbidden",
                    "POIDH transaction proposals are only permitted for local connected agents.".into(),
                ));
            }
            let action_val = args.get("action").cloned()
                .ok_or_else(|| (400, "invalid_argument", "action object is required".into()))?;
            let action: PoidhTxAction = serde_json::from_value(action_val)
                .map_err(|e| (400, "invalid_argument", format!("Invalid POIDH action payload: {e}")))?;
            let rationale = opt_trimmed("rationale")
                .ok_or_else(|| (400, "invalid_argument", "rationale is required for human approval review".into()))?;
            let proposer = opt_trimmed("proposedBy").or(ctx.app_name).unwrap_or("Connected Agent");
            let req = PoidhPrepareTxRequest {
                data_dir: ctx.data_dir, action, policy: &policy,
                private_terms: ctx.private_terms, private_corpus: ctx.private_corpus,
            };
            let op = prepare_poidh_tx_proposal(&req, proposer, rationale, ctx.policy_epoch)
                .await
                .map_err(map_poidh_err)?;
            Ok(json!({
                "status": "awaiting_human_approval", "canSign": false, "submitted": false,
                "opId": op.op_id, "actionKind": op.action_kind, "actionLabel": op.action_label,
                "network": op.network, "reviewedIntentHash": op.reviewed_intent_hash,
                "summaryLines": op.summary_lines, "expiresAtUtc": op.expires_at_utc, "proposedBy": op.proposed_by,
                "message": "Simulated and queued for human review & Touch ID approval in Cloak -> Work -> POIDH.",
            }))
        }
        _ => Err((404, "unknown_tool", format!("Unknown POIDH MCP tool '{name}'."))),
    }
}
