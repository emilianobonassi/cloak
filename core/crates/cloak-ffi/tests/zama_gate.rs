use std::ffi::{CStr, CString};

use serde_json::{Value, json};
use tempfile::tempdir;

fn invoke(op: &str, params: Value) -> Value {
    let req = CString::new(json!({ "op": op, "params": params }).to_string()).unwrap();
    let ptr = unsafe { cloak_ffi::cloak_ffi_invoke(req.as_ptr()) };
    assert!(!ptr.is_null());
    let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
    unsafe { cloak_ffi::cloak_ffi_free_string(ptr) };
    serde_json::from_str(&text).unwrap()
}

#[test]
fn zama_dispatch_strictly_matches_dev_private_funds_feature() {
    if cfg!(feature = "dev-private-funds") {
        let dir = tempdir().unwrap();

        // Status works in dev-private-funds and reports mainnet compile-locked off.
        let status = invoke(
            "zama.status",
            json!({
                "dataDir": dir.path(),
                "network": "sepolia",
                "securityProfile": "anonCloud",
                "offlineSessionEnforced": false,
                "preferTor": true,
                "torSocksProxy": "socks5h://127.0.0.1:9050"
            }),
        );
        assert_eq!(status["ok"], true, "{status}");
        assert_eq!(status["result"]["mainnetAudited"], false);
        assert_eq!(status["result"]["egress"]["allowed"], false);
        assert_eq!(
            status["result"]["egress"]["code"],
            "anon_profile_linkable_activity"
        );

        // Mainnet is compile-locked off even in PrivateCloud with a relayer key.
        let mainnet = invoke(
            "zama.status",
            json!({
                "dataDir": dir.path(),
                "network": "ethereumMainnet",
                "securityProfile": "privateCloud",
                "offlineSessionEnforced": false,
                "preferTor": true,
                "torSocksProxy": "socks5h://127.0.0.1:9050",
                "hasUserRelayerApiKey": true
            }),
        );
        assert_eq!(mainnet["ok"], true, "{mainnet}");
        assert_eq!(mainnet["result"]["egress"]["allowed"], false);
        assert_eq!(mainnet["result"]["egress"]["code"], "mainnet_not_audited");

        // Plain socks5:// (local DNS leak) is rejected fail-closed.
        let bad_socks = invoke(
            "zama.status",
            json!({
                "dataDir": dir.path(),
                "network": "sepolia",
                "securityProfile": "privateCloud",
                "offlineSessionEnforced": false,
                "preferTor": true,
                "torSocksProxy": "socks5://127.0.0.1:9050"
            }),
        );
        assert_eq!(bad_socks["ok"], true, "{bad_socks}");
        assert_eq!(bad_socks["result"]["egress"]["allowed"], false);
        assert_eq!(bad_socks["result"]["egress"]["code"], "invalid_tor_proxy");

        // Onchain operator revoke without a real broadcastTxHash fails closed.
        let fake_revoke = invoke(
            "zama.manage_access_grant",
            json!({
                "dataDir": dir.path(),
                "action": "revoke_operator",
                "grantId": "zop_123"
            }),
        );
        assert_eq!(fake_revoke["ok"], false, "{fake_revoke}");
        assert_eq!(fake_revoke["error"]["code"], "onchain_tx_hash_required");
    } else {
        for op in [
            "zama.status",
            "zama.verify_wrapper_result",
            "zama.prepare_approval_review",
            "zama.execute_verified_action",
            "zama.sign_eip1559_tx",
            "zama.sign_user_decrypt_eip712",
            "zama.reconcile_operation_receipt",
            "zama.dismiss_proposal_batch",
            "zama.manage_access_grant",
            "zama.mcp_call",
        ] {
            let res = invoke(op, json!({}));
            assert_eq!(res["ok"], false, "{op}: {res}");
            assert_eq!(res["error"]["code"], "unknown_op", "{op}: {res}");
        }
    }
}
