use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use mcplex::kernel::acp_bridge::AcpBridge;
use serde_json::{Value, json};

/// Locate the harness binary: explicit env override first, then the workspace
/// `target/{debug,release}` built by `cargo build -p mcp-harness`.
fn harness_bin() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MCPLEX_HARNESS_BIN") {
        let path = PathBuf::from(path);
        if path.exists() {
            return Some(path);
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace = manifest.parent()?.parent()?;
    ["debug", "release"]
        .iter()
        .map(|profile| workspace.join("target").join(profile).join("mcp-harness"))
        .find(|candidate| candidate.exists())
}

#[tokio::test]
async fn acp_prompt_streams_updates_and_completes() {
    let Some(bin) = harness_bin() else {
        eprintln!(
            "skipping ACP bridge test: build `cargo build -p mcp-harness` or set MCPLEX_HARNESS_BIN"
        );
        return;
    };

    let bridge = Arc::new(
        AcpBridge::spawn(&bin, &["acp"])
            .await
            .expect("spawn mcp-harness acp"),
    );
    let init = bridge.initialize().await.expect("initialize");
    assert!(
        init.get("protocolVersion").is_some(),
        "initialize returned {init}"
    );

    let session = bridge
        .new_session(env!("CARGO_MANIFEST_DIR"), json!([]))
        .await
        .expect("session/new");
    let mut updates = bridge.updates();

    let result = {
        let bridge = Arc::clone(&bridge);
        let session = session.clone();
        let prompt = tokio::spawn(async move {
            bridge
                .prompt(&session, "Say hello", "completed", Some(6))
                .await
        });
        tokio::time::timeout(Duration::from_secs(30), prompt)
            .await
            .expect("prompt timed out")
            .expect("prompt task panicked")
            .expect("prompt failed")
    };
    assert_eq!(
        result.get("stopReason").and_then(Value::as_str),
        Some("end_turn"),
        "prompt returned {result}"
    );

    let mut kinds = Vec::new();
    while let Ok(Ok(update)) =
        tokio::time::timeout(Duration::from_millis(200), updates.recv()).await
    {
        if let Some(kind) = update.get("type").and_then(Value::as_str) {
            kinds.push(kind.to_string());
            if kind == "completed" {
                break;
            }
        }
    }
    assert!(
        kinds
            .iter()
            .any(|kind| kind == "thought" || kind == "completed"),
        "session updates: {kinds:?}"
    );

    bridge.kill().await;
}
