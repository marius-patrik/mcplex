use std::sync::Arc;
use std::time::Duration;

use mcp_harness::ptc::{PtcRunner, RhaiRunner};
use mcp_harness::tools::{McpToolBridge, catalog_from_bridge};

#[tokio::test]
async fn rhai_ptc_calls_a_real_mcp_tool() {
    let bridge = Arc::new(
        McpToolBridge::connect_stdio("harness", env!("CARGO_BIN_EXE_mcp-harness"), &[])
            .await
            .expect("connect harness over stdio"),
    );
    let catalog = catalog_from_bridge(bridge.as_ref()).await;
    assert!(
        catalog
            .tools
            .iter()
            .any(|tool| tool.name == "harness.spawn")
    );

    let runner = RhaiRunner::new(bridge, Duration::from_secs(10));
    let outcome = runner
        .run(
            r#"call_tool("harness.spawn", #{goal: "demo", eval_criteria: "done"})"#,
            &catalog,
        )
        .await
        .expect("run rhai");

    assert!(outcome.error.is_none(), "error: {:?}", outcome.error);
    assert_eq!(outcome.tool_calls.len(), 1);
    assert_eq!(outcome.tool_calls[0].name, "harness.spawn");
    assert!(
        outcome
            .value
            .get("task_id")
            .and_then(|value| value.as_str())
            .is_some()
    );
}
