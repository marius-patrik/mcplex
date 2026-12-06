use std::collections::HashMap;

use mcplex::kernel::pool::McpPool;

#[tokio::test]
async fn stdio_round_trip() {
    let binary = env!("CARGO_BIN_EXE_mcplex");
    let pool = McpPool::new();

    pool.connect_stdio("calc", binary, &["mcp".to_string()], &HashMap::new())
        .await
        .expect("connect to mcplex mcp");

    let tools = pool.list_tools("calc").await.expect("list tools");
    let names: Vec<_> = tools.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"echo"), "tools were {names:?}");
    assert!(names.contains(&"add"), "tools were {names:?}");

    let response = pool
        .call_tool("calc", "echo", serde_json::json!({"text": "hi"}))
        .await
        .expect("call echo");
    assert!(
        response.to_string().contains("hi"),
        "response was {response}"
    );
}
