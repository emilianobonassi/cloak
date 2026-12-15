use serde_json::json;

#[test]
fn tacit_review_tool_is_advertised_in_local_capabilities() {
    let caps = cloak_door::context_api::capabilities_json();
    let tools = caps["mcpTools"].as_array().unwrap();
    let has_tacit = tools.iter().any(|v| v == &json!("cloak_tacit_review"));
    assert!(has_tacit, "local capabilities must advertise cloak_tacit_review");
    assert!(
        !cloak_core::is_remote_mcp_safe_tool("cloak_tacit_review"),
        "Remote MCP Bridge must never expose cloak_tacit_review"
    );
}
