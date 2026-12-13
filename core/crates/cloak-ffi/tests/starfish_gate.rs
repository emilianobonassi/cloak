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
    } else {
        assert_eq!(reg["ok"], false, "{reg}");
        assert_eq!(reg["error"]["code"], "unknown_op");
        assert!(!has_tacit, "release catalog must never expose tacit");
    }
}
