use std::{fs, time::Duration};
use alloy::primitives::{Address, B256, U256};
use cloak_wallet::{
    artifacts::{sha256_hex, verify_file_sha256_streaming},
    frames_account::{
        FramesAccountAdapter, FramesActionCall, OwnerFramesAuthorization, PrepareFramesRequest,
        compute_plan_intent_sha256,
    },
    http,
    phase3_swap_ai::{
        MAX_ORACLE_HEARTBEAT_SECS, compute_swap_quote_sha256, format_units_decimal,
        verify_oracle_reference, verify_swap_quote,
    },
    pq_frames::{
        DAISUGI_DEVNET_CHAIN_ID, DAISUGI_NATIVE_FACTORY, DAISUGI_NATIVE_VERIFIER, FramesProfile,
        LeanSphincsAccountSigner, LeanSphincsParamProfile, PINNED_LEAN_VM_PROTOCOL_VERSION,
        PqPublicKey32, PqTxJournal, SealedLeanSphincsRecord,
    },
    privacy_pools::{BrokerPolicy, BrokerRole, PrivacyPoolsBroker},
    protocol::{ChainlinkOracleReference, PrivateSwapQuote, PrivateSwapQuoteRequest},
};
use serde_json::{Value, json};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener, sync::Mutex};

static ENV_LOCK: Mutex<()> = Mutex::const_new(());

fn sample_oracle(now: i64, rate: &str, hb: i64) -> ChainlinkOracleReference {
    ChainlinkOracleReference {
        feed_address: "0x5f4eC3Df9cbd43714FE2740f5E3616155c5b8419".into(),
        pair_label: "USDC/ETH".into(), reference_rate_decimal: rate.into(),
        updated_at_unix: now - 10, heartbeat_seconds: hb, round_id: Some("1".into()),
    }
}

#[test]
fn audit_swap_18_decimals_oracle_heartbeat_underflow_and_decimals_guard() {
    let now = 1_765_000_000;
    assert_eq!(verify_oracle_reference(&sample_oracle(now, "1", MAX_ORACLE_HEARTBEAT_SECS + 1), now).unwrap_err().place, "chainlink meta");
    assert_eq!(verify_oracle_reference(&sample_oracle(now, "1", i64::MAX), now).unwrap_err().place, "chainlink meta");
    assert_eq!(format_units_decimal(123, 40), "0");

    let req = PrivateSwapQuoteRequest {
        source_chain_id: 1, destination_chain_id: 1, sell_token_symbol: "ETH".into(),
        sell_token_address: None, buy_token_symbol: "USDC".into(), buy_token_address: None,
        sell_amount_decimal: "0.001000000000000001".into(), max_slippage_bps: 100,
        preferred_rail: Some("cow".into()), recipient_address: None,
    };
    let mut q = PrivateSwapQuote {
        quote_id: "q-18".into(), rail: "cow".into(), source_chain_id: 1, destination_chain_id: 1,
        sell_token_symbol: "ETH".into(), sell_token_address: None, buy_token_symbol: "USDC".into(),
        buy_token_address: None, sell_amount_decimal: req.sell_amount_decimal.clone(),
        expected_buy_amount_decimal: "2.5000000000000025".into(),
        min_buy_amount_decimal: "2.475000000000002475".into(),
        fee_decimal: "0.00001".into(),
        slippage_bps: 100, price_impact_bps: 5, chainlink_oracle: sample_oracle(now, "2500", 3600),
        isolated_tor_circuit_id: Some("tor-1".into()), router_address: None, recipient_address: None,
        expires_at_unix: now + 180, exact_quote_sha256: String::new(),
    };
    q.exact_quote_sha256 = compute_swap_quote_sha256(&q);
    verify_swap_quote(&req, &q, now, &[]).expect("18-decimal ETH swap quote must verify");

    let mut bad_fee = q.clone();
    bad_fee.fee_decimal = "0.001".into();
    bad_fee.exact_quote_sha256 = compute_swap_quote_sha256(&bad_fee);
    assert_eq!(
        verify_swap_quote(&req, &bad_fee, now, &[]).unwrap_err().place,
        "swap fee ratio"
    );

    let mut tiny = q.clone();
    tiny.sell_amount_decimal = "0.000000000000000001".into();
    tiny.fee_decimal = "0".into();
    tiny.chainlink_oracle.reference_rate_decimal = "0.00000001".into();
    tiny.exact_quote_sha256 = compute_swap_quote_sha256(&tiny);
    assert_eq!(verify_swap_quote(&req, &tiny, now, &[]).unwrap_err().place, "swap oracle underflow");
}

#[tokio::test]
async fn audit_pq_secret_redaction_streaming_hash_and_no_proxy_loopback_gate() {
    let rec = SealedLeanSphincsRecord {
        protocol_version: PINNED_LEAN_VM_PROTOCOL_VERSION,
        param_profile: LeanSphincsParamProfile::KeccakN16W2V64T128H8810F24A10,
        sk_seed: [0x5Au8; 32], predicted_routing_address: "0x1111111111111111111111111111111111111111".into(),
        authorized_pq_pubkey: PqPublicKey32([0x22; 32]), created_at_unix: 1,
    };
    let dbg = format!("{rec:?}");
    assert!(dbg.contains("[REDACTED]") && !dbg.contains("90, 90, 90"));

    let p = std::env::temp_dir().join(format!("cloak-audit-stream-{}.bin", std::process::id()));
    let data = vec![0xABu8; 100_000];
    fs::write(&p, &data).unwrap();
    let digest = sha256_hex(&data);
    assert!(verify_file_sha256_streaming(&p, Some(data.len() as u64), &digest).unwrap());
    assert!(!verify_file_sha256_streaming(&p, Some(data.len() as u64 + 1), &digest).unwrap());
    assert!(!verify_file_sha256_streaming(&p, Some(data.len() as u64), &"0".repeat(64)).unwrap());
    let _ = fs::remove_file(&p);

    let _guard = ENV_LOCK.lock().await;
    let prev_https = std::env::var("HTTPS_PROXY").ok();
    let prev_no = std::env::var("CLOAK_WALLET_NO_PROXY").ok();
    unsafe {
        std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:9050");
        std::env::set_var("CLOAK_WALLET_NO_PROXY", "evil.example");
    }
    assert_eq!(http::build_client("audit", Duration::from_secs(5)).unwrap_err().place, "http no_proxy_non_loopback");
    unsafe { std::env::set_var("CLOAK_WALLET_NO_PROXY", "127.0.0.1:8545,localhost:52000,[::1]:8080"); }
    assert!(http::build_client("audit", Duration::from_secs(5)).is_ok());
    unsafe {
        match prev_https { Some(v) => std::env::set_var("HTTPS_PROXY", v), None => std::env::remove_var("HTTPS_PROXY") }
        match prev_no { Some(v) => std::env::set_var("CLOAK_WALLET_NO_PROXY", v), None => std::env::remove_var("CLOAK_WALLET_NO_PROXY") }
    }
}

#[tokio::test]
async fn audit_frames_rejects_unsigned_tx_tampering_ceiling_tampering_and_receipt_hash_spoof() {
    let _guard = ENV_LOCK.lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let rpc_url = format!("http://{}", listener.local_addr().unwrap());
    let srv = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let mut buf = [0u8; 4096]; let n = s.read(&mut buf).await.unwrap_or(0);
            let req_body = std::str::from_utf8(&buf[..n]).unwrap_or("").split("\r\n\r\n").nth(1).unwrap_or("");
            let v: Value = serde_json::from_str(req_body).unwrap_or_default();
            let res = match v["method"].as_str().unwrap_or("") {
                "eth_getCode" => json!("0x6080604052"),
                "eth_getTransactionCount" => json!("0x0"),
                "eth_gasPrice" => json!("0x3b9aca00"),
                _ => json!({"transactionHash": "0xdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef", "frameReceipts": [{"status": "0x1"}]}),
            };
            let body = json!({"jsonrpc":"2.0","id":1,"result":res}).to_string();
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });
    let dir = std::env::temp_dir().join(format!("cloak-audit-frames-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let signer = LeanSphincsAccountSigner::from_seed_daisugi([0x61; 32], B256::ZERO);
    let routing_hex = signer.routing_address().to_checksum(None);
    let mut pol = BrokerPolicy::new(Duration::from_secs(5));
    pol.allow_loopback_http_for_tests = true;
    pol.allow_url(BrokerRole::PpRpc, &rpc_url).unwrap();
    let mut journal = PqTxJournal::open(&dir, DAISUGI_DEVNET_CHAIN_ID, &[0x77; 32]).unwrap();
    journal.reserve_nonce("op_spoof", DAISUGI_DEVNET_CHAIN_ID, FramesProfile::DaisugiDemo, PINNED_LEAN_VM_PROTOCOL_VERSION, &routing_hex, 7, "intent", 1_700_000_000).unwrap();
    journal.record_attempt("op_spoof", "intent", "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap();
    let mut adapter = FramesAccountAdapter::new(
        DAISUGI_DEVNET_CHAIN_ID, FramesProfile::DaisugiDemo, rpc_url,
        DAISUGI_NATIVE_VERIFIER.parse().unwrap(), DAISUGI_NATIVE_FACTORY.parse().unwrap(),
        signer, journal, PrivacyPoolsBroker::new(pol),
    ).unwrap();
    let plan = adapter.prepare_intent(&PrepareFramesRequest {
        op_id: "op_tamper".into(),
        calls: vec![FramesActionCall { target: Address::repeat_byte(0x33), value_wei: U256::from(1u64), data: vec![], label: "t".into() }],
        atomic_batch: false, max_fee_ceiling_wei: 50_000_000_000_000_000,
    }).await.unwrap();
    let mut ceiling_mod = plan.clone();
    ceiling_mod.max_fee_ceiling_wei += 1;
    assert_ne!(compute_plan_intent_sha256(&ceiling_mod).unwrap(), plan.approved_intent_sha256);

    let mut tampered = plan.clone();
    tampered.unsigned_tx.frames[1].target = Address::repeat_byte(0xEE);
    let auth = OwnerFramesAuthorization { owner_authenticated: true, reviewed_intent_sha256: plan.approved_intent_sha256.clone(), now_unix: 1_700_000_000 };
    assert_eq!(adapter.submit_daisugi_native_frame_tx(&tampered, &auth, vec![]).await.unwrap_err().place, "frames unsigned_tx_tampered");
    assert_eq!(adapter.reconcile("op_spoof").await.unwrap_err().place, "frames receipt_hash_mismatch");
    srv.abort(); let _ = fs::remove_dir_all(&dir);
}
