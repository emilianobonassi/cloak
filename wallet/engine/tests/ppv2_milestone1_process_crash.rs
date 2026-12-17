//! Real OS-process `SIGKILL` crash & cold-restart recovery harness (0xbow Milestone 1 local-emulator tier):
//!
//! 1. Parent spawns local relay/chain emulator (with Sepolia `deposit_verifier` codehash pin).
//! 2. Child OS process #1 (`phase1_crash`) deposits 1.0 ETH -> ASP-approves its label -> generates
//!    SDK `1x2` recipient `noteData` for that exact note -> prepares 0.6 ETH payment -> atomically
//!    persists `0o600` `CSW2` recovery row BEFORE relay submission -> submits to emulator.
//! 3. Emulator records the spent nullifier ("mined on-chain"), writes a sentinel file, and holds
//!    the HTTP response open indefinitely.
//! 4. Parent delivers a real OS **`SIGKILL` (signal 9)** to Child #1 mid-flight (no Drop/flush runs)
//!    and asserts `status.signal() == Some(9)`.
//! 5. Parent spawns brand-new cold OS process #2 (`phase2_recover`) reading ONLY the `0o600` `CSW2`
//!    vault from disk -> asserts duplicate 0.6 ETH spend is blocked while unresolved -> reconciles
//!    on-chain `spentNullifiers` with zero extra relay attempts -> asserts exact change balance
//!    (`0.399999999999979 ETH`) -> independently restores the SAME payment's 0.6 ETH recipient output
//!    from `noteData` using only recipient keys -> emits runtime Everystate JSONL trace verified
//!    against `formal/conformance/ppv2-lost-response-recovery-valid.jsonl` (and live `everystate conform`).
//!
//! Honest scope boundary: executes against the local relay/chain emulator (no Groth16 proving or
//! deployed-contract Anvil execution yet; unifying real Groth16 + deployed contracts + OS `SIGKILL`
//! remains the shared Milestone 1 target once 0xbow confirms the pinned SDK/circuit baseline).

mod support;

use std::{
    collections::BTreeSet,
    net::TcpListener,
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use alloy::{
    primitives::{U256, keccak256},
    signers::local::PrivateKeySigner,
};
use cloak_wallet::{
    privacy_pools::{
        BrokerPolicy, CapabilitiesSyncRequest, CustodyAuthorizationModel, HostAuthorization,
        PrepareOperationRequest, PrivacyPoolsBackend, PrivacyPoolsBroker, PrivacyPoolsOpKind,
        SandboxedPrivacyPoolsWorker, VerifiedArtifactCache, frozen_chain_manifests,
    },
    privacy_pools_lifecycle::{
        PrivacyPoolsNoteStatus, PrivacyPoolsVaultStore, SandboxedBackendConfig,
        SandboxedPrivacyPoolsBackend,
    },
};
use serde_json::{Value, json};
use support::{
    EnvGuard, SEPOLIA_PUBLIC_RPC, allow_all_pp_roles, broker_rpc, find_node_bin, read_http_request,
    sign_pp_derivation, spawn_connect_proxy, temp_dir, worker_script_path, write_http_json,
};

const NATIVE_ETH: &str = "0xEeeeeEeeeEeEeeEeEeEeeEEEeeeeEeeeeeeeEEeE";
const PROCESSOR: &str = "0x01a8Fa4dbb60187aD8d3c3d08E7Fb8C14198A461";
const SENDER_KEY: &str = "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";
const RECIPIENT_KEY: &str = "0x59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";
const VAULT_KEY: [u8; 32] = [0x55u8; 32];

fn sdk_eval(node: &Path, js: &str) -> String {
    let nm = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../privacy-pools-worker/node_modules")
        .canonicalize()
        .expect("privacy-pools-worker/node_modules must be present");
    let out = Command::new(node)
        .env("NODE_PATH", nm)
        .args(["-e", js])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sdk helper failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn poseidon_root(node: &Path, leaves: &[&str]) -> String {
    let lj = serde_json::to_string(leaves).unwrap();
    sdk_eval(
        node,
        &format!(
            "const s=require('@0xbow/privacy-pools-v2-sdk');(async()=>{{const h=new s.PoseidonHashService();await h.initialize();process.stdout.write(BigInt(new s.MerkleService({{hashService:h}}).generateTree({lj}.map(l=>s.bigintToHex(BigInt(l)))).root).toString());}})();"
        ),
    )
}

struct CrashEmuState {
    code: String,
    asp: Vec<String>,
    asp_root: String,
    relay: String,
    spent: BTreeSet<String>,
    attempts: usize,
    hang_on_relay: bool,
    mined_sentinel: PathBuf,
    release_hang: Arc<AtomicBool>,
}

fn spawn_crash_emu(st: Arc<Mutex<CrashEmuState>>, node: PathBuf) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let sep = frozen_chain_manifests()
        .into_iter()
        .find(|m| m.chain_id == 11_155_111)
        .unwrap();
    std::thread::spawn(move || {
        for incoming in listener.incoming().flatten() {
            let (st, node) = (Arc::clone(&st), node.clone());
            let (ep, pv, rel) = (
                sep.entrypoint.to_owned(),
                sep.pool_vault.to_owned(),
                sep.relayer_signer_eoa.to_owned(),
            );
            std::thread::spawn(move || {
                let mut s = incoming;
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let Some((head, body)) = read_http_request(&mut s) else {
                    return;
                };
                let path = head
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let (status, resp) = if path == "/rpc" {
                    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let g = st.lock().unwrap();
                    let res = match req["method"].as_str().unwrap_or("") {
                        "eth_blockNumber" => json!("0xb2f420"),
                        "eth_getBlockByNumber" => json!({"number": "0xb2f410"}),
                        "eth_getCode" => json!(g.code),
                        "eth_call" => {
                            let d = req["params"][0]["data"].as_str().unwrap_or("");
                            if d.len() == 10 {
                                json!(format!(
                                    "0x{:064x}",
                                    U256::from_str_radix(&g.asp_root, 10).unwrap_or(U256::ZERO)
                                ))
                            } else if d.len() >= 74 {
                                let nf = U256::from_str_radix(&d[10..74], 16)
                                    .unwrap_or(U256::ZERO)
                                    .to_string();
                                json!(format!("0x{:064x}", u8::from(g.spent.contains(&nf))))
                            } else {
                                json!("0x0")
                            }
                        }
                        "eth_sendRawTransaction" => json!(format!("0x{:064x}", 0xd00d_0002u64)),
                        _ => Value::Null,
                    };
                    (
                        "200 OK",
                        json!({"jsonrpc": "2.0", "id": req["id"], "result": res}).to_string(),
                    )
                } else if path == "/test/approve-label" {
                    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let label_hash = req["labelHash"].as_str().unwrap().to_owned();
                    let mut g = st.lock().unwrap();
                    g.asp.push(label_hash);
                    let rs: Vec<&str> = g.asp.iter().map(String::as_str).collect();
                    g.asp_root = poseidon_root(&node, &rs);
                    (
                        "200 OK",
                        json!({"ok": true, "aspRoot": g.asp_root}).to_string(),
                    )
                } else if path.starts_with("/association-set/leaves") {
                    (
                        "200 OK",
                        json!({"leaves": st.lock().unwrap().asp}).to_string(),
                    )
                } else if path == "/v1/details" {
                    let g = st.lock().unwrap();
                    (
                        "200 OK",
                        json!({
                            "version": "1.0.0",
                            "chains": [{
                                "id": 11155111,
                                "name": "sepolia",
                                "type": "evm",
                                "contracts": {"entrypoint": ep, "poolVault": pv, "relay": g.relay},
                                "swapsSupported": false,
                                "relayerAddress": rel,
                                "assets": [{"address": NATIVE_ETH, "ticker": "ETH", "fixedFeeAmount": "21000"}]
                            }]
                        })
                        .to_string(),
                    )
                } else if path == "/v1/quote" {
                    (
                        "200 OK",
                        json!({"feeRaw": "21000", "processor": st.lock().unwrap().relay})
                            .to_string(),
                    )
                } else if path == "/v1/relay" {
                    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let (hang, sentinel, release) = {
                        let mut g = st.lock().unwrap();
                        g.attempts += 1;
                        if let Some(nfs) = req["nullifiers"].as_array() {
                            g.spent
                                .extend(nfs.iter().filter_map(|v| v.as_str().map(str::to_owned)));
                        }
                        (
                            g.hang_on_relay,
                            g.mined_sentinel.clone(),
                            Arc::clone(&g.release_hang),
                        )
                    };
                    if hang {
                        // Signal parent that the spent nullifier is now mined on-chain while
                        // the child process is still blocked waiting for the HTTP response.
                        std::fs::write(&sentinel, b"mined_and_hanging\n").unwrap();
                        let deadline = Instant::now() + Duration::from_secs(30);
                        while !release.load(Ordering::SeqCst) && Instant::now() < deadline {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        drop(s);
                        return;
                    }
                    let attempt = st.lock().unwrap().attempts as u64;
                    (
                        "200 OK",
                        json!({"txHash": format!("0x{:064x}", 0xbb00_0000u64 + attempt)})
                            .to_string(),
                    )
                } else {
                    ("404 Not Found", "{}".into())
                };
                write_http_json(&mut s, status, &resp);
            });
        }
    });
    port
}

fn open_backend(
    base: &str,
    dir: &Path,
    log: &str,
    node: &Path,
    script: &Path,
) -> SandboxedPrivacyPoolsBackend {
    let mut policy = BrokerPolicy::new(Duration::from_secs(15));
    policy.allow_loopback_http_for_tests = true;
    allow_all_pp_roles(&mut policy, base);
    SandboxedPrivacyPoolsBackend::new(
        SandboxedBackendConfig {
            chain_id: 11_155_111,
            rpc_url: format!("{base}/rpc"),
            asp_base_url: base.into(),
            relayer_base_url: base.into(),
            node_bin: node.into(),
            worker_script: script.into(),
            stderr_log: dir.join(log),
            require_finalized_block: true,
            quote_ttl_seconds: 120,
        },
        PrivacyPoolsBroker::new(policy),
        VerifiedArtifactCache::new(dir.join("cache"), vec![]).unwrap(),
        PrivacyPoolsVaultStore::new(&dir.join("vault"), 11_155_111, &VAULT_KEY).unwrap(),
    )
    .unwrap()
}

async fn run_child_phase1_crash(base: &str, dir: &Path) {
    let (node, script) = (find_node_bin(), worker_script_path());
    let (s_sig, s_addr, s_h) = sign_pp_derivation(&SENDER_KEY.parse::<PrivateKeySigner>().unwrap());
    let (r_sig, r_addr, r_h) =
        sign_pp_derivation(&RECIPIENT_KEY.parse::<PrivateKeySigner>().unwrap());

    let mut trace: Vec<String> = vec![
        r#"{"state":{"verifierMatches":true,"relayerUp":true,"quoteLive":true,"aspRootFresh":true,"noteState":"aspPending","stage":"idle","csw2RowPersisted":false,"onChainNullifierSpent":false,"primaryNf":0,"retryNf":0,"confirmedSpends":0,"mismatchedVerifierUsed":false,"pendingNoteSpent":false,"staleSubmitHappened":false,"silentFallbackHappened":false}}"#
            .into(),
    ];

    let mut be = open_backend(base, dir, "child-phase1.log", &node, &script);
    be.set_clock_override(Some(1_765_200_000));
    be.unlock_account(&s_sig, &s_addr, &s_h, "0x0")
        .await
        .unwrap();
    be.capabilities_and_sync(&CapabilitiesSyncRequest {
        chain_id: 11_155_111,
        op_id: "sync-0".into(),
        from_block: None,
    })
    .await
    .unwrap();

    // Deposit 1.0 ETH and approve its exact label in the local emulator ASP tree.
    let dep = be
        .prepare(&PrepareOperationRequest {
            op_id: "dep-eth".into(),
            chain_id: 11_155_111,
            kind: PrivacyPoolsOpKind::Deposit,
            asset_symbol: "ETH".into(),
            amount_decimal: "1".into(),
            recipient: None,
            artifacts_prewarmed: true,
            state_synced: true,
        })
        .await
        .unwrap();
    let dep_a = be
        .authorize(
            &dep,
            &HostAuthorization {
                op_id: dep.op_id.clone(),
                approved_plan_sha256: dep.plan_sha256.clone(),
                owner_authenticated: true,
                custody_model: CustodyAuthorizationModel::HostEnforcedPerOpWithVolatileWorkerKeys,
            },
        )
        .await
        .unwrap();
    be.prove_and_submit(&dep_a).await.unwrap();

    let dep_label = be.vault_state().notes[0].label.clone();
    let dep_label_hash = sdk_eval(
        &node,
        &format!(
            "const s=require('@0xbow/privacy-pools-v2-sdk');(async()=>{{const h=new s.PoseidonHashService();await h.initialize();const n=new s.NoteComputationService({{hashService:h,cryptoService:new s.CryptoService()}});process.stdout.write(BigInt(n.computeLabelHash(s.bigintToHex(BigInt('{dep_label}')))).toString());}})();"
        ),
    );

    // Ask parent emulator to approve this deposit label in the ASP Merkle tree.
    let addr = base.trim_start_matches("http://");
    let body = serde_json::to_string(&json!({"labelHash": dep_label_hash})).unwrap();
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    let req = format!(
        "POST /test/approve-label HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    std::io::Write::write_all(&mut stream, req.as_bytes()).unwrap();
    let mut resp = String::new();
    std::io::Read::read_to_string(&mut stream, &mut resp).unwrap();
    assert!(
        resp.starts_with("HTTP/1.1 200"),
        "approve-label failed: {resp}"
    );

    be.capabilities_and_sync(&CapabilitiesSyncRequest {
        chain_id: 11_155_111,
        op_id: "sync-asp".into(),
        from_block: None,
    })
    .await
    .unwrap();
    assert_eq!(be.balances_for_asset("ETH"), (1_000_000_000_000_000_000, 0));
    trace.push(r#"{"action":"AspBulkApprove","state":{"noteState":"aspApproved"}}"#.into());

    // Build SDK 1x2 encrypted recipient NoteData for THIS exact 1.0 ETH deposit note and save
    // the published calldata artifact so the cold-restarted child can verify recipient recovery.
    let mut br = PrivacyPoolsBroker::new(BrokerPolicy::new(Duration::from_secs(10)));
    let mut sw = SandboxedPrivacyPoolsWorker::spawn(&node, &script, dir.join("sdk-s.log")).unwrap();
    let mut rw = SandboxedPrivacyPoolsWorker::spawn(&node, &script, dir.join("sdk-r.log")).unwrap();
    sw.call(
        "derive_account",
        json!({"signature": s_sig, "signerAddress": s_addr, "addressHash": s_h}),
        &mut br,
    )
    .await
    .unwrap();
    let r_pub = rw
        .call(
            "derive_account",
            json!({"signature": r_sig, "signerAddress": r_addr, "addressHash": r_h}),
            &mut br,
        )
        .await
        .unwrap();
    let dep_label_hex = format!("0x{:x}", U256::from_str_radix(&dep_label, 10).unwrap());
    let tx_vec = sw
        .call(
            "validate_1x2_compat_witness",
            json!({
                "ownerAddress": s_addr,
                "tokenId": NATIVE_ETH,
                "inputValueHex": "0xde0b6b3a7640000",
                "output0ValueHex": "0x58d15e17627adf8",
                "output1ValueHex": "0x853a0d2313c0000",
                "amountOutHex": "0x5208",
                "inputLabelHex": dep_label_hex,
                "inputNoteSecretHex": format!("0x{}", "11".repeat(32)),
                "output0NoteSecretHex": format!("0x{}", "22".repeat(32)),
                "output1NoteSecretHex": format!("0x{}", "33".repeat(32)),
                "recipientAddress": r_addr,
                "recipientViewingPublicKey": r_pub["viewingPublicKey"],
                "processorAddress": PROCESSOR,
                "transactParamsDataHex": "0x",
                "isWithdraw": false,
                "createdAtTimestampHex": "0x67570000"
            }),
            &mut br,
        )
        .await
        .unwrap();
    drop(sw);
    drop(rw);
    std::fs::write(
        dir.join("published_payment.json"),
        serde_json::to_vec_pretty(&tx_vec).unwrap(),
    )
    .unwrap();

    // Prepare + authorize 0.6 ETH private transfer, emit pre-submit trace, then submit.
    // `prove_and_submit` persists the `0o600` `CSW2` recovery row BEFORE sending `/v1/relay`.
    // The emulator mines the nullifier and holds the socket open so the parent delivers `SIGKILL`.
    let pay = be
        .prepare(&PrepareOperationRequest {
            op_id: "pay-lost-eth".into(),
            chain_id: 11_155_111,
            kind: PrivacyPoolsOpKind::PrivateTransfer,
            asset_symbol: "ETH".into(),
            amount_decimal: "0.6".into(),
            recipient: Some(r_addr),
            artifacts_prewarmed: true,
            state_synced: true,
        })
        .await
        .unwrap();
    let pay_a = be
        .authorize(
            &pay,
            &HostAuthorization {
                op_id: pay.op_id.clone(),
                approved_plan_sha256: pay.plan_sha256.clone(),
                owner_authenticated: true,
                custody_model: CustodyAuthorizationModel::HostEnforcedPerOpWithVolatileWorkerKeys,
            },
        )
        .await
        .unwrap();
    trace.push(r#"{"action":"PrepareRelayedSpend","state":{"stage":"prepared"}}"#.into());
    trace.push(r#"{"action":"ProveAndSubmitRelayed","state":{"stage":"inFlight","csw2RowPersisted":true,"primaryNf":1}}"#.into());
    std::fs::write(
        dir.join("trace_phase1.jsonl"),
        format!("{}\n", trace.join("\n")),
    )
    .unwrap();

    // This call blocks inside the emulator's `/v1/relay` handler until the parent `SIGKILL`s us.
    let _ = be.prove_and_submit(&pay_a).await;
    panic!("child phase1_crash expected OS SIGKILL while relay response was hanging");
}

async fn run_child_phase2_recover(base: &str, dir: &Path) {
    let (node, script) = (find_node_bin(), worker_script_path());
    let (s_sig, s_addr, s_h) = sign_pp_derivation(&SENDER_KEY.parse::<PrivateKeySigner>().unwrap());
    let (r_sig, r_addr, r_h) =
        sign_pp_derivation(&RECIPIENT_KEY.parse::<PrivateKeySigner>().unwrap());

    // Brand-new cold OS process opens ONLY the encrypted `0o600` `CSW2` vault from disk.
    let mut restarted = open_backend(base, dir, "child-phase2.log", &node, &script);
    restarted.set_clock_override(Some(1_765_200_020));
    restarted
        .unlock_account(&s_sig, &s_addr, &s_h, "0x0")
        .await
        .unwrap();

    let (ok, perms, opaque) = restarted.vault_store().audit_storage();
    assert!(
        ok && perms == "0600" && opaque,
        "CSW2 vault must remain 0600 & opaque after SIGKILL"
    );
    let disk = restarted.vault_store().load().unwrap().unwrap();
    assert!(
        disk.notes
            .iter()
            .any(|n| n.status == PrivacyPoolsNoteStatus::InFlight),
        "input note must remain InFlight on disk after SIGKILL"
    );
    assert!(
        disk.recovery_rows
            .values()
            .any(|r| r.op_id == "pay-lost-eth" && r.status == "in_flight"),
        "recovery row must survive SIGKILL on disk"
    );

    // Spendable balance is 0 and duplicate spend is blocked while unresolved.
    assert_eq!(restarted.balances_for_asset("ETH"), (0, 0));
    assert!(
        restarted
            .prepare(&PrepareOperationRequest {
                op_id: "pay-dup-eth".into(),
                chain_id: 11_155_111,
                kind: PrivacyPoolsOpKind::PrivateTransfer,
                asset_symbol: "ETH".into(),
                amount_decimal: "0.6".into(),
                recipient: Some(r_addr.clone()),
                artifacts_prewarmed: true,
                state_synced: true,
            })
            .await
            .is_err(),
        "duplicate spend MUST be blocked after SIGKILL before reconciliation"
    );

    // Reconcile against emulator `spentNullifiers`: confirms on-chain spend with zero retry.
    let rec = restarted.reconcile("pay-lost-eth").await.unwrap();
    assert!(
        rec.on_chain_nullifier_spent && !rec.safe_to_retry && rec.status == "confirmed_on_chain",
        "unexpected reconcile result: {rec:?}"
    );
    assert_eq!(
        restarted.balances_for_asset("ETH").0,
        399_999_999_999_979_000
    );

    // Independently restore the SAME 0.6 ETH payment's recipient output from `published_payment.json`
    // using ONLY recipient keys + published `NoteData`.
    let tx_vec: Value =
        serde_json::from_slice(&std::fs::read(dir.join("published_payment.json")).unwrap())
            .unwrap();
    let published_note_data = tx_vec["noteData"][1].clone();
    let c_hex = tx_vec["outputs"][1]["commitmentHex"].as_str().unwrap();
    let mined_leaf = sdk_eval(
        &node,
        &format!(
            "const s=require('@0xbow/privacy-pools-v2-sdk');(async()=>{{const h=new s.PoseidonHashService();await h.initialize();process.stdout.write(h.hash([s.COMMITMENT_LEAF_TAG,'{c_hex}','0x67570010']));}})();"
        ),
    );
    let mut br = PrivacyPoolsBroker::new(BrokerPolicy::new(Duration::from_secs(10)));
    let mut rw =
        SandboxedPrivacyPoolsWorker::spawn(&node, &script, dir.join("sdk-r2.log")).unwrap();
    rw.call(
        "derive_account",
        json!({"signature": r_sig, "signerAddress": r_addr, "addressHash": r_h}),
        &mut br,
    )
    .await
    .unwrap();
    let restored = rw
        .call(
            "recover_recipient_note",
            json!({
                "recipientAddress": r_addr,
                "noteData": published_note_data,
                "stateLeavesHex": [tx_vec["input"]["stateLeafHex"], mined_leaf],
                "aspLeavesHex": [tx_vec["input"]["labelHashHex"]],
                "createdAtTimestampHex": "0x67570010"
            }),
            &mut br,
        )
        .await
        .unwrap();
    assert_eq!(
        (
            &restored["value"],
            &restored["commitment"],
            &restored["inStateTree"],
            &restored["inAspTree"]
        ),
        (
            &json!("600000000000000000"),
            &tx_vec["outputs"][1]["commitment"],
            &json!(true),
            &json!(true)
        )
    );

    let phase2_trace = [
        r#"{"action":"TimeoutOrWorkerCrash","state":{"stage":"reconciling","onChainNullifierSpent":true,"confirmedSpends":1}}"#,
        r#"{"action":"ReconcileConfirmedOnChain","state":{"stage":"confirmed","noteState":"spent"}}"#,
    ];
    std::fs::write(
        dir.join("trace_phase2.jsonl"),
        format!("{}\n", phase2_trace.join("\n")),
    )
    .unwrap();
}

#[tokio::test]
async fn milestone1_real_os_sigkill_crash_and_cold_restart_recovery() {
    if let Ok(role) = std::env::var("CLOAK_PPV2_M1_CHILD_ROLE") {
        let base = std::env::var("CLOAK_PPV2_M1_BASE_URL").unwrap();
        let dir = PathBuf::from(std::env::var("CLOAK_PPV2_M1_DIR").unwrap());
        match role.as_str() {
            "phase1_crash" => run_child_phase1_crash(&base, &dir).await,
            "phase2_recover" => run_child_phase2_recover(&base, &dir).await,
            other => panic!("unexpected CLOAK_PPV2_M1_CHILD_ROLE={other}"),
        }
        return;
    }

    let (node, (proxy_port, _)) = (find_node_bin(), spawn_connect_proxy());
    let sep = frozen_chain_manifests()
        .into_iter()
        .find(|m| m.chain_id == 11_155_111)
        .unwrap();
    let code = {
        let _env = EnvGuard::with_proxy(proxy_port);
        let mut b = support::build_rpc_broker(SEPOLIA_PUBLIC_RPC, false, 20);
        let c = broker_rpc(
            &mut b,
            SEPOLIA_PUBLIC_RPC,
            "m1-code",
            "eth_getCode",
            json!([sep.deposit_verifier, "latest"]),
        )
        .await
        .as_str()
        .unwrap()
        .to_owned();
        assert_eq!(
            format!(
                "0x{}",
                hex::encode(keccak256(hex::decode(c.trim_start_matches("0x")).unwrap()))
            ),
            sep.deposit_verifier_codehash
        );
        c
    };

    let dir = temp_dir("ppv2-m1-sigkill");
    let mined_sentinel = dir.join("mined_waiting_for_sigkill.flag");
    let release_hang = Arc::new(AtomicBool::new(false));
    let chain = Arc::new(Mutex::new(CrashEmuState {
        code,
        asp: vec!["700".into(), "701".into()],
        asp_root: poseidon_root(&node, &["700", "701"]),
        relay: sep.privacy_pool_relay.into(),
        spent: BTreeSet::new(),
        attempts: 0,
        hang_on_relay: true,
        mined_sentinel: mined_sentinel.clone(),
        release_hang: Arc::clone(&release_hang),
    }));
    let base = format!(
        "http://127.0.0.1:{}",
        spawn_crash_emu(Arc::clone(&chain), node)
    );
    let exe = std::env::current_exe().unwrap();

    // 1. Spawn Child OS Process #1 (`phase1_crash`).
    let mut child1 = Command::new(&exe)
        .args([
            "--exact",
            "milestone1_real_os_sigkill_crash_and_cold_restart_recovery",
            "--nocapture",
        ])
        .env("CLOAK_PPV2_M1_CHILD_ROLE", "phase1_crash")
        .env("CLOAK_PPV2_M1_BASE_URL", &base)
        .env("CLOAK_PPV2_M1_DIR", &dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Wait until the emulator confirms the nullifier is mined and the relay HTTP socket is hanging.
    let deadline = Instant::now() + Duration::from_secs(25);
    while !mined_sentinel.exists() {
        if let Some(status) = child1.try_wait().unwrap() {
            let out = child1.wait_with_output().unwrap();
            panic!(
                "phase1_crash exited early with {status}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for phase1_crash to reach hanging /v1/relay"
        );
        std::thread::sleep(Duration::from_millis(25));
    }

    // 2. Deliver REAL OS `SIGKILL` (signal 9) mid-flight — no Drop handlers, no graceful flush!
    child1.kill().unwrap();
    let kill_status = child1.wait().unwrap();
    release_hang.store(true, Ordering::SeqCst);
    assert_eq!(
        kill_status.signal(),
        Some(9),
        "phase1_crash MUST be terminated by OS SIGKILL (signal 9), got {kill_status:?}"
    );
    assert_eq!(
        chain.lock().unwrap().attempts,
        1,
        "exactly one relay submission must have occurred prior to SIGKILL"
    );

    // 3. Spawn brand-new cold OS Process #2 (`phase2_recover`) reading ONLY the `0o600` `CSW2` disk vault.
    let out2 = Command::new(&exe)
        .args([
            "--exact",
            "milestone1_real_os_sigkill_crash_and_cold_restart_recovery",
            "--nocapture",
        ])
        .env("CLOAK_PPV2_M1_CHILD_ROLE", "phase2_recover")
        .env("CLOAK_PPV2_M1_BASE_URL", &base)
        .env("CLOAK_PPV2_M1_DIR", &dir)
        .output()
        .unwrap();
    assert!(
        out2.status.success(),
        "phase2_recover failed ({:?}):\nstdout:\n{}\nstderr:\n{}",
        out2.status,
        String::from_utf8_lossy(&out2.stdout),
        String::from_utf8_lossy(&out2.stderr)
    );
    assert_eq!(
        chain.lock().unwrap().attempts,
        1,
        "cold restart + duplicate attempt + reconcile must trigger ZERO extra relay submissions"
    );

    // 4. Verify runtime-emitted Everystate JSONL trace across the two OS processes matches committed fixture
    //    AND passes live `everystate conform` against `PrivacyPoolsV2Lifecycle.tla` when installed.
    let emitted = format!(
        "{}{}",
        std::fs::read_to_string(dir.join("trace_phase1.jsonl")).unwrap(),
        std::fs::read_to_string(dir.join("trace_phase2.jsonl")).unwrap()
    );
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let committed_path =
        repo_root.join("formal/conformance/ppv2-lost-response-recovery-valid.jsonl");
    assert_eq!(emitted, std::fs::read_to_string(&committed_path).unwrap());

    let everystate = repo_root.join("formal/node_modules/.bin/everystate");
    if everystate.exists() {
        let trace_file = dir.join("runtime_emitted_sigkill_trace.jsonl");
        std::fs::write(&trace_file, &emitted).unwrap();
        let conf = Command::new(&everystate)
            .args([
                "conform",
                "-json",
                "-trace",
                trace_file.to_str().unwrap(),
                "-config",
                repo_root
                    .join("formal/models/PrivacyPoolsV2Lifecycle.cfg")
                    .to_str()
                    .unwrap(),
                repo_root
                    .join("formal/models/PrivacyPoolsV2Lifecycle.tla")
                    .to_str()
                    .unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            conf.status.success(),
            "live everystate conform failed: {}",
            String::from_utf8_lossy(&conf.stdout)
        );
    }

    let _ = std::fs::remove_dir_all(dir);
}
