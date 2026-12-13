use serde_json::json;

#[test]
fn tacit_review_tool_matches_compile_time_feature_gate() {
    let caps = cloak_door::context_api::capabilities_json();
    let tools = caps["mcpTools"].as_array().unwrap();
    let has_tacit = tools.iter().any(|v| v == &json!("cloak_tacit_review"));
    assert_eq!(has_tacit, cfg!(feature = "dev-private-funds"));
}
