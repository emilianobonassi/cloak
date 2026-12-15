use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use cloak_core::poidh::{
    PoidhError, PoidhFeedFilter, PoidhFeedSort, PoidhNetwork, PoidhPinningProvider,
    PoidhPrepareTxRequest, PoidhRpcPolicy, PoidhTxAction, clear_poidh_pinning_config,
    create_poidh_wallet, decode_chainlink_eth_usd_round, dismiss_prepared_poidh_op,
    fetch_poidh_bounties_feed, fetch_poidh_claim_media, poidh_pinning_status,
    prepare_poidh_tx_proposal, save_poidh_pinning_config, shield_step1_transfer_base_eth_tor,
    sniff_safe_raster_mime,
};
use cloak_core::{PendingProposalStatus, SecurityProfile, collect_pending_proposals};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn poidh_10x_media_magic_byte_sniffing_rejects_svg_html_and_scripts() {
    assert_eq!(
        sniff_safe_raster_mime(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00]),
        Some("image/png")
    );
    assert_eq!(
        sniff_safe_raster_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
        Some("image/jpeg")
    );
    assert_eq!(sniff_safe_raster_mime(b"GIF89a..."), Some("image/gif"));
    assert_eq!(
        sniff_safe_raster_mime(b"RIFF\x10\x00\x00\x00WEBPxxxx"),
        Some("image/webp")
    );
    // Active/vector/web payloads must be hard-rejected.
    assert_eq!(
        sniff_safe_raster_mime(
            b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>"
        ),
        None
    );
    assert_eq!(
        sniff_safe_raster_mime(b"<!DOCTYPE html><html></html>"),
        None
    );
    assert_eq!(sniff_safe_raster_mime(b"%PDF-1.7\n"), None);
}

#[test]
fn poidh_10x_chainlink_eth_usd_decoder_guards_negative_zero_and_valid() {
    let mut valid = [0u8; 160];
    // answer = 3420_50000000 ($3,420.50 with 8 decimals)
    let answer: u128 = 342_050_000_000;
    valid[48..64].copy_from_slice(&answer.to_be_bytes());
    let updated_at: u64 = 1_797_300_000;
    valid[120..128].copy_from_slice(&updated_at.to_be_bytes());
    let (price, ts) = decode_chainlink_eth_usd_round(&valid).unwrap();
    assert!((price - 3420.5).abs() < 1e-6);
    assert_eq!(ts, updated_at);

    // Negative int256 (two's complement MSB set) must fail.
    let mut negative = valid;
    negative[32] = 0xFF;
    assert!(matches!(
        decode_chainlink_eth_usd_round(&negative),
        Err(PoidhError::RpcDecode(_))
    ));

    // Zero price must fail.
    let mut zero = valid;
    zero[32..64].fill(0);
    assert!(matches!(
        decode_chainlink_eth_usd_round(&zero),
        Err(PoidhError::RpcDecode(_))
    ));
}

#[test]
fn poidh_10x_pinning_config_seals_owner_only_and_enforces_loopback_kubo() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path();

    assert!(!poidh_pinning_status(data_dir).configured);

    // Non-loopback Kubo endpoint must be rejected.
    assert!(matches!(
        save_poidh_pinning_config(
            data_dir,
            PoidhPinningProvider::LocalKubo,
            None,
            Some("https://evil.example:5001")
        ),
        Err(PoidhError::UnsafeProofUrl(_))
    ));

    // Valid loopback Kubo succeeds and reports configured without leaking credentials.
    let st = save_poidh_pinning_config(
        data_dir,
        PoidhPinningProvider::LocalKubo,
        None,
        Some("http://127.0.0.1:5001"),
    )
    .unwrap();
    assert!(st.configured);
    assert_eq!(st.provider, Some(PoidhPinningProvider::LocalKubo));

    // Clear removes pinning.seal cleanly.
    let cleared = clear_poidh_pinning_config(data_dir).unwrap();
    assert!(!cleared.configured);

    // Pinata JWT rejects whitespace / too short and seals valid JWT cleanly.
    assert!(
        save_poidh_pinning_config(
            data_dir,
            PoidhPinningProvider::PinataJwt,
            Some("short"),
            None
        )
        .is_err()
    );
    let pinata = save_poidh_pinning_config(
        data_dir,
        PoidhPinningProvider::PinataJwt,
        Some("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.testtokenpayload"),
        None,
    )
    .unwrap();
    assert!(pinata.configured);
    assert_eq!(pinata.provider, Some(PoidhPinningProvider::PinataJwt));
}

#[tokio::test]
async fn poidh_10x_feed_etag_media_unwrapping_and_proposal_inbox_e2e() {
    let feed_hits = Arc::new(AtomicUsize::new(0));
    let feed_hits_c = Arc::clone(&feed_hits);

    let png_bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    let png_c = png_bytes.clone();

    let app = Router::new()
        .route(
            "/bounties/data",
            get(move |headers: HeaderMap| {
                let hits = Arc::clone(&feed_hits_c);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    if headers
                        .get("if-none-match")
                        .and_then(|v| v.to_str().ok())
                        == Some("\"v1-poidh\"")
                    {
                        return StatusCode::NOT_MODIFIED.into_response();
                    }
                    let body = json!({
                        "items": [
                            {
                                "id": 1271, "onChainId": 285, "chainId": 8453,
                                "url": "https://poidh.xyz/base/bounty/1271",
                                "title": "Zero claim high reward", "description": "Take a sunset photo.",
                                "amount": "500000000000000000", "priceUsd": 1700.0,
                                "issuer": "0x1111111111111111111111111111111111111111",
                                "inProgress": true, "isCanceled": false, "isVoting": false,
                                "isMultiplayer": true, "isJoinedBounty": false,
                                "hasClaims": false, "hasParticipants": false,
                                "createdAt": "1797300000", "album": "publicgoods"
                            },
                            {
                                "id": 42, "onChainId": 42, "chainId": 666666666,
                                "url": "https://poidh.xyz/degen/bounty/42",
                                "title": "Retired Degen", "description": "Must be skipped",
                                "amount": "1000",
                                "issuer": "0x1111111111111111111111111111111111111111",
                                "inProgress": true, "isCanceled": false, "isVoting": false,
                                "isMultiplayer": false, "hasClaims": false, "hasParticipants": false
                            }
                        ],
                        "nextCursor": "next-1"
                    });
                    let mut resp = Json(body).into_response();
                    resp.headers_mut()
                        .insert("etag", HeaderValue::from_static("\"v1-poidh\""));
                    resp
                }
            }),
        )
        .route(
            "/meta.json",
            get(|State(base_url): State<String>| async move {
                Json(json!({
                    "name": "Sunset Proof",
                    "description": "Clean photo",
                    "image": format!("{base_url}/proof.png")
                }))
            }),
        )
        .route(
            "/proof.png",
            get(move || {
                let bytes = png_c.clone();
                async move { (StatusCode::OK, [("content-type", "image/png")], bytes) }
            }),
        )
        .route(
            "/evil.svg",
            get(|| async {
                (
                    StatusCode::OK,
                    [("content-type", "image/svg+xml")],
                    "<svg><script>alert(1)</script></svg>",
                )
            }),
        )
        .route(
            "/rpc",
            post(|Json(batch): Json<Vec<Value>>| async move {
                let mut pw = vec![0u8; 32];
                pw[31] = 10; // 10 wei withdrawable
                let pw_hex = format!("0x{}", hex::encode(pw));
                let out: Vec<Value> = batch
                    .into_iter()
                    .map(|req| {
                        let id = req["id"].as_u64().unwrap_or(0);
                        let method = req["method"].as_str().unwrap_or("");
                        match method {
                            "eth_chainId" => json!({"jsonrpc": "2.0", "id": id, "result": "0x2105"}),
                            "eth_getCode" => json!({"jsonrpc": "2.0", "id": id, "result": "0x"}),
                            "eth_getBalance" => json!({"jsonrpc": "2.0", "id": id, "result": "0xde0b6b3a7640000"}),
                            "eth_getTransactionCount" => json!({"jsonrpc": "2.0", "id": id, "result": "0x1"}),
                            "eth_getBlockByNumber" => json!({"jsonrpc": "2.0", "id": id, "result": {"baseFeePerGas": "0x3b9aca00", "timestamp": "0x69400000"}}),
                            "eth_maxPriorityFeePerGas" => json!({"jsonrpc": "2.0", "id": id, "result": "0xf4240"}),
                            "eth_estimateGas" => json!({"jsonrpc": "2.0", "id": id, "result": "0xc350"}),
                            "eth_call" => json!({"jsonrpc": "2.0", "id": id, "result": pw_hex}),
                            _ => json!({"jsonrpc": "2.0", "id": id, "result": "0x"}),
                        }
                    })
                    .collect();
                Json(Value::Array(out))
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let router = app.with_state(base_url.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let policy = PoidhRpcPolicy {
        profile: SecurityProfile::PrivateCloud,
        offline: false,
        prefer_tor: false,
        tor_socks_proxy: None,
        rpc_url_override: Some(format!("{base_url}/rpc")),
        allow_loopback_rpc_for_test: true,
    };

    // 1. Feed fetch filters retired Degen and hits ETag 304 on second call.
    let filter = PoidhFeedFilter {
        zero_claims_only: true,
        sort: PoidhFeedSort::HighestReward,
        base_url_override: Some(base_url.clone()),
        ..Default::default()
    };
    let first = fetch_poidh_bounties_feed(&filter, &policy).await.unwrap();
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.skipped_legacy_or_invalid, 1);
    assert!(!first.cached_not_modified);
    assert_eq!(first.items[0].album.as_deref(), Some("publicgoods"));

    let second = fetch_poidh_bounties_feed(&filter, &policy).await.unwrap();
    assert!(second.cached_not_modified);
    assert_eq!(second.items.len(), 1);

    // 2. Claim media unwraps ERC-721 JSON -> PNG and hard-rejects SVG.
    let media = fetch_poidh_claim_media(&format!("{base_url}/meta.json"), &policy)
        .await
        .unwrap();
    assert_eq!(media.mime_type, "image/png");
    assert_eq!(media.metadata_name.as_deref(), Some("Sunset Proof"));

    assert!(matches!(
        fetch_poidh_claim_media(&format!("{base_url}/evil.svg"), &policy).await,
        Err(PoidhError::UnsafeProofUrl(_))
    ));

    // 3. Agent proposal surfaces in Personal Agent Home collect_pending_proposals & respects PolicyEpoch.
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path();
    create_poidh_wallet(data_dir).unwrap();
    let req = PoidhPrepareTxRequest {
        data_dir,
        action: PoidhTxAction::Withdraw {
            network: PoidhNetwork::Base,
        },
        policy: &policy,
        private_terms: &[],
        private_corpus: &[],
    };
    let prop = prepare_poidh_tx_proposal(&req, "Claude Code", "Withdraw earned Base bounty ETH", 7)
        .await
        .unwrap();
    assert_eq!(prop.proposed_by.as_deref(), Some("Claude Code"));
    assert_eq!(prop.policy_epoch, Some(7));

    let snap_ok = collect_pending_proposals(data_dir, SecurityProfile::PrivateCloud, false, 7);
    let item = snap_ok
        .items
        .iter()
        .find(|i| i.domain_id == "poidh" && i.id == prop.op_id)
        .expect("POIDH proposal in unified inbox");
    assert_eq!(item.status, PendingProposalStatus::Pending);

    // PolicyEpoch bump must mark proposal Stale!
    let snap_drifted = collect_pending_proposals(data_dir, SecurityProfile::PrivateCloud, false, 8);
    let drifted = snap_drifted
        .items
        .iter()
        .find(|i| i.domain_id == "poidh" && i.id == prop.op_id)
        .expect("POIDH proposal still visible as stale");
    assert_eq!(drifted.status, PendingProposalStatus::Stale);

    // Dismiss removes unsigned prepared proposal cleanly.
    assert!(dismiss_prepared_poidh_op(data_dir, &prop.op_id).unwrap());
    let snap_after = collect_pending_proposals(data_dir, SecurityProfile::PrivateCloud, false, 7);
    assert!(!snap_after.items.iter().any(|i| i.id == prop.op_id));

    // 4. Private Funds Step-1 Base ETH transfer MUST reject clearnet when not in loopback test mode.
    let no_tor_policy = PoidhRpcPolicy {
        profile: SecurityProfile::PrivateCloud,
        offline: false,
        prefer_tor: false,
        tor_socks_proxy: None,
        rpc_url_override: None,
        allow_loopback_rpc_for_test: false,
    };
    assert!(matches!(
        shield_step1_transfer_base_eth_tor(
            data_dir,
            "0x1111111111111111111111111111111111111111",
            "1000000000000000",
            &no_tor_policy
        )
        .await,
        Err(PoidhError::Blocked(_))
    ));

    server.abort();
}
