use std::sync::Arc;
use std::time::Duration;

use mcp_harness::models::PtcLanguage;
use mcp_harness::ptc::{PtcRunner, RhaiRunner, SubprocessRunner};
use mcp_harness::tools::{MockToolBridge, ToolCatalog, ToolSpec};
use serde_json::json;

fn catalog() -> ToolCatalog {
    ToolCatalog::new(vec![ToolSpec {
        name: "echo".to_string(),
        description: "echo".to_string(),
        input_schema: json!({"type": "object"}),
    }])
}

#[tokio::test]
async fn rhai_calls_a_tool_and_returns_its_value() {
    let bridge = Arc::new(MockToolBridge::new());
    let runner = RhaiRunner::new(bridge, Duration::from_secs(5));
    let outcome = runner
        .run(
            "call_tool(\"echo\", \"{\\\"text\\\":\\\"hi\\\"}\")",
            &catalog(),
        )
        .await
        .expect("run rhai");

    assert_eq!(outcome.value, json!({"text": "hi"}));
    assert!(outcome.error.is_none());
    assert_eq!(outcome.tool_calls.len(), 1);
    assert_eq!(outcome.tool_calls[0].name, "echo");
    assert!(outcome.tool_calls[0].ok);
}

#[tokio::test]
async fn rhai_native_tool_function_works() {
    let bridge = Arc::new(MockToolBridge::new());
    let runner = RhaiRunner::new(bridge, Duration::from_secs(5));
    let outcome = runner
        .run("echo(#{\"text\": \"hi\"})", &catalog())
        .await
        .expect("run rhai");
    assert!(outcome.value.to_string().contains("hi"));
    assert_eq!(outcome.tool_calls.len(), 1);
}

#[tokio::test]
async fn malformed_scripts_do_not_panic() {
    let bridge = Arc::new(MockToolBridge::new());
    let runner = RhaiRunner::new(bridge, Duration::from_secs(5));
    let outcome = runner.run("let x = ;", &ToolCatalog::default()).await;
    if let Ok(outcome) = outcome {
        assert!(outcome.error.is_some());
    }
    assert!(runner.run("", &ToolCatalog::default()).await.is_err());
}

async fn assert_subprocess(runtime: PtcLanguage, binary: &str, script: &str) {
    let runner = SubprocessRunner::new(runtime, Duration::from_secs(5));
    let installed = std::process::Command::new(binary)
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    let result = runner.run(script, &ToolCatalog::default()).await;
    if installed {
        let outcome = result.expect("installed runtime should execute");
        assert_eq!(outcome.value["ok"], true);
    } else {
        let error = result.expect_err("missing runtime must fail").to_string();
        assert!(
            error.contains("not installed"),
            "error was not clear: {error}"
        );
    }
}

#[tokio::test]
async fn missing_subprocess_runtime_gives_a_clear_error() {
    assert_subprocess(
        PtcLanguage::TypeScript,
        "node",
        "console.log(JSON.stringify({ok:true}))",
    )
    .await;
    assert_subprocess(
        PtcLanguage::Python,
        "python3",
        "import json; print(json.dumps({'ok': True}))",
    )
    .await;
}
