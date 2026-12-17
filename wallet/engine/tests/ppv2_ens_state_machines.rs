//! Deterministic state-machine & ENS/CCIP-Read hardening tests for Privacy Pools v2 + ENS.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use cloak_wallet::{
    chain::QuorumRpc,
    http::{build_client, has_active_proxy},
    privacy_pools::PrivacyPoolsOpKind,
    privacy_pools_lifecycle::{
        PrivacyPoolsNoteStatus, PrivacyPoolsRecoveryRow, PrivacyPoolsVaultState,
        PrivacyPoolsVaultStore,
    },
    privacy_pools_live::{
        PrivacyPoolsLiveSession, PrivacyPoolsSyncRequest, transition_note_status,
    },
    stealth::{
        MAX_CCIP_RESPONSE_BYTES, dns_encode_ens_name, read_bounded_ccip_body, resolve_ens_over_tor,
        validate_ccip_gateway_url, validate_resolvable_ens_name,
    },
};
use serde_json::{Value, json};

fn spawn_mock_ens_rpc(responses: Vec<Option<String>>) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    let count_bg = Arc::clone(&count);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let idx = count_bg.fetch_add(1, Ordering::SeqCst);
            let Some(slot) = responses.get(idx) else { break };
            let mut s = stream;
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let Some(result_hex) = slot else {
                // Deliberately drop socket without HTTP response to simulate transport failure.
                drop(s);
                continue;
            };
            let req_text = String::from_utf8_lossy(&buf[..n]);
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("{}");
            let id = serde_json::from_str::<Value>(body_str)
                .ok()
                .and_then(|v| v.get("id").cloned())
                .unwrap_or(json!(1));
            let resp_body = json!({ "jsonrpc": "2.0", "id": id, "result": result_hex }).to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = s.write_all(http_resp.as_bytes());
        }
    });
    (port, count)
}

#[test]
fn ens_name_validation_and_ccip_ssrf_cgnat_ipv4_mapped_guards() {
    assert!(validate_resolvable_ens_name("vitalik.eth").is_ok());
    assert!(validate_resolvable_ens_name("Sub.Domain.ETH.").is_ok());
    for bad in ["", "eth", "-leading.eth", "trailing-.eth", "bücher.eth"] {
        assert!(validate_resolvable_ens_name(bad).is_err(), "must reject {bad:?}");
    }
    let too_long = format!("{}.eth", "a".repeat(250));
    assert!(validate_resolvable_ens_name(&too_long).is_err());

    assert_eq!(
        dns_encode_ens_name("Alice.Base.ETH.").unwrap(),
        b"\x05alice\x04base\x03eth\x00".to_vec()
    );
    assert!(dns_encode_ens_name("-bad.base.eth").is_err());

    assert!(validate_ccip_gateway_url("https://ccip.ens.xyz/v1/{sender}/{data}.json").is_ok());
    assert!(validate_ccip_gateway_url("https://[2606:4700:4700::1111]/v1/a").is_ok());
    for (url, expected_place) in [
        ("http://ccip.ens.xyz/a", "ens ccip_non_https"),
        ("https://user:pass@ccip.ens.xyz/a", "ens ccip_credentials"),
        ("https://service.internal/a", "ens ccip_ssrf_host"),
        ("https://localhost./a", "ens ccip_ssrf_host"),
        ("https://api.internal./a", "ens ccip_ssrf_host"),
        ("https://printer.local./a", "ens ccip_ssrf_host"),
        ("https://router.home.arpa./a", "ens ccip_ssrf_host"),
        ("https://127.0.0.1./a", "ens ccip_ssrf_ip"),
        ("https://0177.0.0.1/a", "ens ccip_ssrf_ip"),
        ("https://2130706433/a", "ens ccip_ssrf_ip"),
        ("https://0x7f000001/a", "ens ccip_ssrf_ip"),
        ("https://127.1/a", "ens ccip_ssrf_ip"),
        ("https://0.1.2.3/a", "ens ccip_ssrf_ip"),
        ("https://240.0.0.1/a", "ens ccip_ssrf_ip"),
        ("https://192.0.0.1/a", "ens ccip_ssrf_ip"),
        ("https://198.18.0.1/a", "ens ccip_ssrf_ip"),
        ("https://192.0.2.1/a", "ens ccip_ssrf_ip"),
        ("https://100.64.0.1/a", "ens ccip_ssrf_ip"),
        ("https://100.127.255.254/a", "ens ccip_ssrf_ip"),
        ("https://[::127.0.0.1]/a", "ens ccip_ssrf_ip"),
        ("https://[::ffff:127.0.0.1]/a", "ens ccip_ssrf_ip"),
        ("https://[::ffff:100.64.0.1]/a", "ens ccip_ssrf_ip"),
        ("https://[::ffff:169.254.169.254]/a", "ens ccip_ssrf_ip"),
        ("https://[fec0::1]/a", "ens ccip_ssrf_ip"),
        ("https://[2001:db8::1]/a", "ens ccip_ssrf_ip"),
        ("https://[64:ff9b::127.0.0.1]/a", "ens ccip_ssrf_ip"),
    ] {
        assert_eq!(
            validate_ccip_gateway_url(url).unwrap_err().place,
            expected_place,
            "unexpected rejection for {url}"
        );
    }
}

#[tokio::test]
async fn ccip_body_reader_rejects_oversized_content_length_and_chunked_streams() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for (idx, mut stream) in listener.incoming().flatten().take(3).enumerate() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut req = [0u8; 1024];
            let _ = stream.read(&mut req);
            match idx {
                // 0: Oversized Content-Length declared upfront (body not even sent).
                0 => {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        MAX_CCIP_RESPONSE_BYTES + 1
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                }
                // 1: Chunked stream with no Content-Length exceeding 64 KiB mid-stream.
                1 => {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                    );
                    let chunk = vec![b'a'; 16 * 1024];
                    for _ in 0..5 {
                        let header = format!("{:x}\r\n", chunk.len());
                        if stream.write_all(header.as_bytes()).is_err()
                            || stream.write_all(&chunk).is_err()
                            || stream.write_all(b"\r\n").is_err()
                        {
                            break;
                        }
                    }
                    let _ = stream.write_all(b"0\r\n\r\n");
                }
                // 2: Exact 64 KiB boundary succeeds.
                _ => {
                    let payload = vec![b'z'; MAX_CCIP_RESPONSE_BYTES];
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&payload);
                }
            }
        }
    });

    let client = build_client("test-ccip-cap", Duration::from_secs(5)).unwrap();
    let url = format!("http://127.0.0.1:{port}/ccip");

    let r0 = client.get(&url).send().await.unwrap();
    assert_eq!(read_bounded_ccip_body(r0).await.unwrap_err().place, "ens ccip_size");

    let r1 = client.get(&url).send().await.unwrap();
    assert_eq!(read_bounded_ccip_body(r1).await.unwrap_err().place, "ens ccip_size");

    let r2 = client.get(&url).send().await.unwrap();
    assert_eq!(read_bounded_ccip_body(r2).await.unwrap().len(), MAX_CCIP_RESPONSE_BYTES);
}

#[tokio::test]
async fn ens_resolution_handles_wildcard_propagates_rpc_errors_and_reports_honest_tor_flag() {
    let zero_word = format!("0x{}", "00".repeat(32));
    let true_word = format!("0x{}01", "00".repeat(31));
    let resolver_word = "0x000000000000000000000000231b0ee14048e9dccd1d247744d114a4eb5e8e63";
    let target_word = "0x000000000000000000000000d8da6bf26964af9d7eed9e03e53415d37aa96045";
    let empty_abi_str = format!("0x{:064x}{:064x}", 32u64, 0u64);
    // ABI-encoded `bytes` wrapping ABI-encoded `address` (`target_word`): offset=32, len=32, data=target_word.
    let wrapped_target = format!("0x{:064x}{:064x}{}", 32u64, 32u64, &target_word[2..]);
    // ABI-encoded `bytes` wrapping ABI-encoded empty `string`: offset=32, len=64, data=empty_abi_str.
    let wrapped_empty_str = format!("0x{:064x}{:064x}{}", 32u64, 64u64, &empty_abi_str[2..]);

    // 1. ENSIP-10 wildcard resolution for Basename (`alice.base.eth`):
    //    resolver(alice.base.eth)=0 -> resolver(base.eth)=resolver -> supportsInterface(0x9061b923)=true
    //    -> IExtendedResolver.resolve(dns, addr) -> IExtendedResolver.resolve(dns, text).
    let (p1, _) = spawn_mock_ens_rpc(vec![
        Some(zero_word.clone()),
        Some(resolver_word.into()),
        Some(true_word),
        Some(wrapped_target),
        Some(wrapped_empty_str),
    ]);
    let rpc1 = QuorumRpc::new(&[format!("http://127.0.0.1:{p1}").parse().unwrap()]).unwrap();
    let wrec = resolve_ens_over_tor(&rpc1, "Alice.Base.ETH.", None).await.unwrap();
    assert_eq!(wrec.name, "alice.base.eth");
    assert_eq!(wrec.address.as_deref(), Some("0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045"));
    assert!(wrec.wildcard_used);
    assert_eq!(wrec.routed_via_isolated_tor, has_active_proxy());

    // 1b. Parent resolver that does NOT support ENSIP-10 (supportsInterface=false) fails closed.
    let (p1b, _) = spawn_mock_ens_rpc(vec![
        Some(zero_word.clone()),
        Some(resolver_word.into()),
        Some(zero_word.clone()),
    ]);
    let rpc1b = QuorumRpc::new(&[format!("http://127.0.0.1:{p1b}").parse().unwrap()]).unwrap();
    let err1b = resolve_ens_over_tor(&rpc1b, "alice.base.eth", None).await.unwrap_err();
    assert_eq!(err1b.place, "ens wildcard_unsupported");

    // 1c. All ancestors returning zero resolver fails closed with `ens no_resolver`.
    let (p1c, _) = spawn_mock_ens_rpc(vec![
        Some(zero_word.clone()),
        Some(zero_word.clone()),
        Some(zero_word),
    ]);
    let rpc1c = QuorumRpc::new(&[format!("http://127.0.0.1:{p1c}").parse().unwrap()]).unwrap();
    let err1c = resolve_ens_over_tor(&rpc1c, "nobody.base.eth", None).await.unwrap_err();
    assert_eq!(err1c.place, "ens no_resolver");

    // 1d. Subdomain nesting beyond MAX_ENS_WILDCARD_DEPTH (8) fails closed before RPC.
    let err1d = resolve_ens_over_tor(&rpc1c, "a.b.c.d.e.f.g.h.eth", None).await.unwrap_err();
    assert_eq!(err1d.place, "ens wildcard_depth");

    // 2. Dropped socket on addr(node) propagates `ens rpc` error instead of silent Ok(None).
    let (p2, _) = spawn_mock_ens_rpc(vec![Some(resolver_word.into()), None]);
    let rpc2 = QuorumRpc::new(&[format!("http://127.0.0.1:{p2}").parse().unwrap()]).unwrap();
    let err2 = resolve_ens_over_tor(&rpc2, "vitalik.eth", None).await.unwrap_err();
    assert_eq!(err2.place, "ens rpc");

    // 3. Valid direct resolution reports `wildcard_used == false` and honest Tor flag.
    let (p3, _) = spawn_mock_ens_rpc(vec![
        Some(resolver_word.into()),
        Some(target_word.into()),
        Some(empty_abi_str),
    ]);
    let rpc3 = QuorumRpc::new(&[format!("http://127.0.0.1:{p3}").parse().unwrap()]).unwrap();
    let rec = resolve_ens_over_tor(&rpc3, "Vitalik.ETH.", None).await.unwrap();
    assert_eq!(rec.name, "vitalik.eth");
    assert_eq!(rec.address.as_deref(), Some("0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045"));
    assert!(!rec.wildcard_used);
    assert_eq!(rec.routed_via_isolated_tor, has_active_proxy());
}

#[test]
fn ppv2_sync_request_compat_note_transitions_and_recovery_outcome_lookup() {
    use PrivacyPoolsNoteStatus::*;
    assert!(!serde_json::from_str::<PrivacyPoolsSyncRequest>("{}").unwrap().rescan_notes);
    assert!(serde_json::from_str::<PrivacyPoolsSyncRequest>(r#"{"rescanNotes":true}"#).unwrap().rescan_notes);
    assert!(serde_json::from_str::<PrivacyPoolsSyncRequest>(r#"{"rescan_notes":true}"#).unwrap().rescan_notes);

    assert_eq!(transition_note_status(InFlight, RagequitExited).unwrap(), RagequitExited);
    assert_eq!(transition_note_status(InFlight, Spent).unwrap(), Spent);
    for (from, to) in [
        (Spent, RagequitExited),
        (RagequitExited, Spent),
        (AspApprovedSpendable, AspScreeningPending),
        (Spent, InFlight),
    ] {
        assert_eq!(transition_note_status(from, to).unwrap_err().place, "pp note invalid_transition");
    }

    let dir = std::env::temp_dir().join(format!("pp-sm-ext-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let secret = [0x66u8; 32];
    let store = PrivacyPoolsVaultStore::new(&dir, 8453, &secret).unwrap();
    let mk = |op: &str, st: &str, tx: &str| PrivacyPoolsRecoveryRow {
        op_id: op.into(), kind: PrivacyPoolsOpKind::RelayedWithdraw, chain_id: 8453,
        processor_address: "0x01a8Fa4dbb60187aD8d3c3d08E7Fb8C14198A461".into(),
        plan_sha256: "a".repeat(64), asp_root: "r1".into(), input_nullifiers: vec!["1".into()],
        output_commitments: vec![], status: st.into(), tx_hash: Some(tx.into()),
        created_at_unix: 1_760_000_000, pre_flight_note_statuses: BTreeMap::new(),
        pending_output_note: None, tx_nonce: None, fee_commitment_expires_at_unix: None,
        signer_address: None,
    };
    let mut state = PrivacyPoolsVaultState { chain_id: 8453, ..Default::default() };
    let tx_ok = format!("0x{}", "ab".repeat(32));
    let tx_rev = format!("0x{}", "cd".repeat(32));
    let tx_inf = format!("0x{}", "ef".repeat(32));
    state.recovery_rows.insert("k1".into(), mk("op-1", "confirmed_on_chain", &tx_ok));
    state.recovery_rows.insert("k2".into(), mk("op-2", "reverted_on_chain", &tx_rev));
    state.recovery_rows.insert("k3".into(), mk("op-3", "in_flight", &tx_inf));
    store.save(&state).unwrap();

    let sess = PrivacyPoolsLiveSession::open_if_supported(8453, "http://127.0.0.1:1".into(), &dir, &secret).unwrap().unwrap();
    assert_eq!(sess.recovery_row_outcome_by_tx(&tx_ok.to_uppercase()), Some("confirmed_on_chain"));
    assert_eq!(sess.recovery_row_outcome_by_tx(&tx_rev), Some("reverted_on_chain"));
    assert_eq!(sess.recovery_row_outcome_by_tx("0x0000"), None);
    let live = sess.live_state();
    assert_eq!(live.in_flight_ops.len(), 1);
    assert_eq!(live.in_flight_ops[0].op_id, "op-3");
    let _ = fs::remove_dir_all(&dir);
}
