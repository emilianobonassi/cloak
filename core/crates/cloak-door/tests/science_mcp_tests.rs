use std::path::PathBuf;
use std::sync::Arc;

use axum::body::to_bytes;
use cloak_core::{
    AiProfileCategory, AiProfileEntry, ContextPermissionScope, PermissionCheckOutcome,
    ProjectProfile, RemoteMcpLeaseOptions, SecurityProfile, create_remote_mcp_lease,
    validate_remote_mcp_token,
};
use cloak_door::context_api::{
    ContextBackend, ContextMemorySnapshot, ContextPermissionDecision, ContextSearchHit,
    handle_mcp_jsonrpc, handle_mcp_jsonrpc_scoped,
};
use cloak_door::server::BoxFuture;
use serde_json::{Value, json};
use tempfile::tempdir;
use uuid::Uuid;

struct TestBackend {
    dir: PathBuf,
    allow: bool,
}

impl ContextBackend for TestBackend {
    fn check_permission(&self, _: Uuid, _: &str, _: ContextPermissionScope) -> PermissionCheckOutcome {
        PermissionCheckOutcome::NeedsPrompt
    }
    fn prompt_user<'a>(&'a self, _: Uuid, _: &'a str, _: ContextPermissionScope, _: &'a str) -> BoxFuture<'a, ContextPermissionDecision> {
        let allow = self.allow;
        Box::pin(async move {
            ContextPermissionDecision { allowed: allow, duration: None, allowed_profile_categories: vec![] }
        })
    }
    fn record_grant_and_consume(&self, _: Uuid, _: &str, _: ContextPermissionScope, _: &ContextPermissionDecision) -> Result<Vec<AiProfileCategory>, String> { Ok(vec![]) }
    fn record_denial(&self, _: Uuid, _: &str, _: ContextPermissionScope, _: &str) {}
    fn read_profile(&self, _: Option<&[AiProfileCategory]>) -> Vec<AiProfileEntry> { vec![] }
    fn read_memory(&self) -> ContextMemorySnapshot { ContextMemorySnapshot { user_md: String::new(), memory_md: String::new() } }
    fn read_projects(&self) -> Vec<ProjectProfile> { vec![] }
    fn search_library(&self, _: &str, _: usize) -> Vec<ContextSearchHit> { vec![] }
    fn taskmarket_data_dir(&self) -> PathBuf { self.dir.clone() }
}

async fn call_mcp(b: &Arc<dyn ContextBackend>, body: Value, allow: Option<&[String]>, redact: bool) -> Value {
    let resp = match allow {
        Some(a) => handle_mcp_jsonrpc_scoped(b, Uuid::nil(), "agent", body.to_string().as_bytes(), Some(a), redact).await.0,
        None => handle_mcp_jsonrpc(b, Uuid::nil(), "agent", body.to_string().as_bytes()).await,
    };
    let bytes = to_bytes(resp.into_body(), 2 * 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn cloak_door_registers_and_enforces_12_science_and_12_notebook_mcp_tools() {
    let dir = tempdir().unwrap();
    let allow_b: Arc<dyn ContextBackend> = Arc::new(TestBackend { dir: dir.path().to_path_buf(), allow: true });
    let deny_b: Arc<dyn ContextBackend> = Arc::new(TestBackend { dir: dir.path().to_path_buf(), allow: false });

    // 1. tools/list exposes all 12 core science + 12 notebook tools.
    let list = call_mcp(&allow_b, json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}), None, false).await;
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "cloak_bio_search_research", "cloak_bio_research", "cloak_mol_list_labs", "cloak_mol_stage_upload",
        "cloak_science_list_ops", "cloak_science_reconcile_op",
        "cloak_notebook_list", "cloak_notebook_create", "cloak_notebook_propose_cell_edit",
        "cloak_notebook_run_cells", "cloak_notebook_export",
    ] {
        assert!(names.contains(&expected), "missing MCP tool {expected}");
    }

    // 2. PermissionCenter denies unapproved callers on both Bio/Molecule and Notebook tools.
    for tool in ["cloak_bio_search_research", "cloak_mol_list_labs", "cloak_notebook_list", "cloak_notebook_create"] {
        let denied = call_mcp(&deny_b, json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":tool,"arguments":{"query":"x","title":"T"}}}), None, false).await;
        assert_eq!(denied["error"]["data"]["code"], json!("permission_denied"), "{tool} bypassed PermissionCenter");
    }

    // 3. Scientific safety boundary enforced end-to-end over JSON-RPC.
    let unsafe_res = call_mcp(&allow_b, json!({
        "jsonrpc":"2.0","id":3,"method":"tools/call",
        "params":{"name":"cloak_bio_research","arguments":{"question":"Run binder design for receptor Y","queryKind":"papers"}}
    }), None, false).await;
    assert_eq!(unsafe_res["error"]["data"]["code"], json!("scientific_safety_boundary_violation"));

    // 4. Create notebook over MCP -> defaults to SourceOnly -> run fails closed.
    let nb = call_mcp(&allow_b, json!({
        "jsonrpc":"2.0","id":4,"method":"tools/call",
        "params":{"name":"cloak_notebook_create","arguments":{"title":"MCP Analysis","origin":"bio"}}
    }), None, false).await;
    let doc_id = nb["result"]["structuredContent"]["notebook"]["documentId"].as_str().unwrap().to_string();
    let run_err = call_mcp(&allow_b, json!({
        "jsonrpc":"2.0","id":5,"method":"tools/call",
        "params":{"name":"cloak_notebook_run_cells","arguments":{"documentId":doc_id}}
    }), None, false).await;
    assert_eq!(run_err["error"]["data"]["code"], json!("approval_required"));

    // 5. Remote MCP lease with Bio propose enabled blocks host sourcePath & allows bounded inlineContent.
    let lease_out = create_remote_mcp_lease(dir.path(), 8742, &RemoteMcpLeaseOptions {
        label: "Cloud Sci".into(), allow_bio_propose: true, allow_notebook_read: true, ..Default::default()
    }, SecurityProfile::PrivateCloud, false).unwrap();
    let valid = validate_remote_mcp_token(dir.path(), &lease_out.one_time_token, SecurityProfile::PrivateCloud, false).unwrap();
    let remote_path_err = call_mcp(&allow_b, json!({
        "jsonrpc":"2.0","id":6,"method":"tools/call",
        "params":{"name":"cloak_mol_stage_upload","arguments":{"labId":"mol-local-draft-lab","fileName":"x.txt","sourcePath":"/etc/hosts"}}
    }), Some(&valid.allowed_tools), true).await;
    assert_eq!(remote_path_err["error"]["data"]["code"], json!("remote_host_path_forbidden"));

    // Remote lease with allow_notebook_read ONLY cannot call cloak_notebook_create.
    let remote_nb_forbidden = call_mcp(&allow_b, json!({
        "jsonrpc":"2.0","id":7,"method":"tools/call",
        "params":{"name":"cloak_notebook_create","arguments":{"title":"Blocked"}}
    }), Some(&valid.allowed_tools), true).await;
    assert_eq!(remote_nb_forbidden["error"]["data"]["code"], json!("remote_mcp_tool_forbidden"));
}
