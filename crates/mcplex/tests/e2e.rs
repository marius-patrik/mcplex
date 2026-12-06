use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use mcplex::kernel::acp_bridge::AcpBridge;
use serde_json::{Value, json};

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

/// End-to-end: a prompt against the real `mcp-harness acp` binary drives the CTM
/// and streams `thought` + `plan` + `completed` session updates. The mock LLM is
/// scripted through `MCPLEX_LLM_SCRIPT` so the plan is deterministic.
#[tokio::test]
async fn task_reaches_thought_plan_and_completed_events() {
    let Some(bin) = harness_bin() else {
        eprintln!(
            "skipping e2e test: build `cargo build -p mcp-harness` or set MCPLEX_HARNESS_BIN"
        );
        return;
    };

    let script = json!([
        ["reason_tick", {
            "intent": "spawn_plan",
            "subtasks": [{
                "temp_id": "t1",
                "goal": "inspect the workspace",
                "eval_criteria": "inspection complete",
                "target_agent": {"type": "local_ctm"}
            }]
        }]
    ])
    .to_string();

    let bridge = Arc::new(
        AcpBridge::spawn_with_env(&bin, &["acp"], &[("MCPLEX_LLM_SCRIPT", script.as_str())])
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
                .prompt(&session, "plan and finish", "completed", Some(8))
                .await
        });
        tokio::time::timeout(Duration::from_secs(45), prompt)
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
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, updates.recv()).await {
            Ok(Ok(update)) => {
                if let Some(kind) = update.get("type").and_then(Value::as_str) {
                    kinds.push(kind.to_string());
                    if kind == "completed" {
                        break;
                    }
                }
            }
            Ok(Err(_)) | Err(_) => break,
        }
    }

    for expected in ["thought", "plan", "completed"] {
        assert!(
            kinds.iter().any(|kind| kind == expected),
            "missing `{expected}` in session updates: {kinds:?}"
        );
    }

    bridge.kill().await;
}
