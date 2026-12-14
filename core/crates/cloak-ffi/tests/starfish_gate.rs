use std::ffi::{CStr, CString};

use serde_json::{json, Value};

fn invoke(op: &str, params: Value) -> Value {
    let req = CString::new(json!({ "op": op, "params": params }).to_string()).unwrap();
    let ptr = unsafe { cloak_ffi::cloak_ffi_invoke(req.as_ptr()) };
    assert!(!ptr.is_null());
    let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
    unsafe { cloak_ffi::cloak_ffi_free_string(ptr) };
    serde_json::from_str(&text).unwrap()
}

#[test]
fn starfish_dispatch_matches_dev_private_funds_feature() {
    let reg = invoke("starfish.registry", json!({}));
    let catalog = invoke("providers.integration_catalog", json!({}));
    assert_eq!(catalog["ok"], true, "{catalog}");
    let has_tacit = catalog["result"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == "tacit");
    if cfg!(feature = "dev-private-funds") {
        assert_eq!(reg["ok"], true, "{reg}");
        assert!(reg["result"]["quantumStatusNotice"]
            .as_str()
            .unwrap()
            .contains("ML-KEM-768"));
        let chk = invoke("starfish.review_checklist", json!({ "path": "STARFISH" }));
        assert_eq!(chk["ok"], true, "{chk}");
        assert!(has_tacit, "dev-private-funds catalog must expose tacit");

        // Fail closed on LocalOnly / missing Tor
        let live_blocked = invoke(
            "starfish.live_status",
            json!({
                "securityProfile": "localOnly",
                "offlineSessionEnforced": false,
                "torSocksProxy": "socks5h://127.0.0.1:9050",
                "requestId": "test-live-1"
            }),
        );
        assert_eq!(live_blocked["ok"], false, "{live_blocked}");
        assert_eq!(live_blocked["error"]["code"], "starfish_offline_blocked");

        let pq_missing_tor = invoke(
            "starfish.pq_coverage",
            json!({
                "securityProfile": "anonCloud",
                "offlineSessionEnforced": false,
                "torSocksProxy": null,
                "account": "0x0000000000000c9e1d42cbd694a1dd3715e22d83",
                "requestId": "test-pq-1"
            }),
        );
        assert_eq!(pq_missing_tor["ok"], false, "{pq_missing_tor}");
        assert_eq!(pq_missing_tor["error"]["code"], "starfish_needs_tor");

        let vanity = invoke(
            "starfish.mine_vanity_batch",
            json!({
                "scheme": "tacit_create3",
                "startNonce": 0,
                "iterations": 16
            }),
        );
        assert_eq!(vanity["ok"], true, "{vanity}");

        let cancel = invoke("starfish.cancel", json!({ "requestId": "test-live-1" }));
        assert_eq!(cancel["ok"], true, "{cancel}");
    } else {
        for op in [
            "starfish.registry",
            "starfish.live_status",
            "starfish.pq_coverage",
            "starfish.mine_vanity_batch",
            "starfish.cancel",
        ] {
            let res = invoke(op, json!({}));
            assert_eq!(res["ok"], false, "{op}: {res}");
            assert_eq!(res["error"]["code"], "unknown_op", "{op}: {res}");
        }
        assert!(!has_tacit, "release catalog must never expose tacit");
    }
}
