use std::sync::Arc;

use mcp_harness::ctm::{Ctm, CtmConfig, SpawnRequest};
use mcp_harness::event::EventHub;
use mcp_harness::llm::{LlmClient, MockLlmClient};
use mcp_harness::models::{A2aTaskState, ArtifactKind};
use mcp_harness::store::{HarnessStore, MemHarnessStore, TaskRecord};
use mcp_harness::tools::{MockToolBridge, ToolBridge, ToolSpec};
use serde_json::json;

fn echo_tool() -> ToolSpec {
    ToolSpec {
        name: "echo".to_string(),
        description: "echo arguments".to_string(),
        input_schema: json!({"type": "object"}),
    }
}

fn build(
    llm: Arc<dyn LlmClient>,
    tools: Arc<dyn ToolBridge>,
    config: CtmConfig,
) -> (Arc<Ctm>, Arc<dyn HarnessStore>) {
    let store: Arc<dyn HarnessStore> = Arc::new(MemHarnessStore::new());
    let ctm = Ctm::new(store.clone(), EventHub::new(), llm, tools, config);
    (ctm, store)
}

async fn seed(store: &Arc<dyn HarnessStore>, goal: &str, max_ticks: u32) -> TaskRecord {
    let task = TaskRecord::new(goal, "criteria", max_ticks);
    store.create_task(&task).await.expect("create task");
    task
}

fn execute_echo() -> serde_json::Value {
    json!({
        "intent": "execute_ptc",
        "runtime": "rhai",
        "objective": "echo",
        "required_servers": [],
        "script": "call_tool(\"echo\", \"{\\\"text\\\":\\\"hi\\\"}\")"
    })
}

#[tokio::test]
async fn thought_ptc_audit_completed() {
    let llm = MockLlmClient::new();
    llm.push("reason_tick", execute_echo());
    llm.push("reason_tick", json!({"intent": "check_done"}));
    llm.push(
        "audit_and_eval",
        json!({"pass": true, "score": 1.0, "gaps": []}),
    );
    let tools = Arc::new(MockToolBridge::new().with_tool(echo_tool()));
    let config = CtmConfig {
        summarize_every: 100,
        ..CtmConfig::default()
    };
    let (ctm, store) = build(Arc::new(llm), tools, config);
    let task = seed(&store, "echo hello", 4).await;

    ctm.run_task(&task.id).await.expect("run");
    let finished = store.get_task(task.id).await.unwrap().unwrap();
    assert_eq!(finished.state, A2aTaskState::Completed);
    assert!(
        finished
            .stm
            .iter()
            .any(|entry| entry.thought.contains("ptc"))
    );

    let events = store.events(task.id).await.unwrap();
    assert!(events.iter().any(|e| e.kind == "thought"));
    assert!(events.iter().any(|e| e.kind == "tool_call"));
    assert!(events.iter().any(|e| e.kind == "completed"));
}

#[tokio::test]
async fn failing_eval_pivots_rewinds_and_persists_anti_pattern() {
    let llm = MockLlmClient::new();
    llm.push("reason_tick", execute_echo());
    llm.push("reason_tick", json!({"intent": "check_done"}));
    llm.push("reason_tick", execute_echo());
    llm.push("reason_tick", json!({"intent": "check_done"}));
    llm.push(
        "audit_and_eval",
        json!({"pass": false, "score": 0.1, "gaps": ["wrong"], "next_hint": "retry"}),
    );
    llm.push(
        "audit_and_eval",
        json!({"pass": true, "score": 1.0, "gaps": []}),
    );
    llm.push(
        "analyze_failure",
        json!({
            "why_failed": "tool output was ignored",
            "anti_pattern": "ignore tool output",
            "new_approach": "use the tool output",
            "rewind_to_tick": 0
        }),
    );
    let tools = Arc::new(MockToolBridge::new().with_tool(echo_tool()));
    let config = CtmConfig {
        summarize_every: 100,
        ..CtmConfig::default()
    };
    let (ctm, store) = build(Arc::new(llm), tools, config);
    let task = seed(&store, "recover", 6).await;

    ctm.run_task(&task.id).await.expect("run");
    let finished = store.get_task(task.id).await.unwrap().unwrap();
    assert_eq!(finished.state, A2aTaskState::Completed);
    assert!(!finished.failed_approaches.is_empty());

    let artifacts = store.list_artifacts().await.unwrap();
    assert!(
        artifacts
            .iter()
            .any(|artifact| artifact.kind == ArtifactKind::AntiPattern),
        "anti-pattern artifact was not persisted"
    );
    let events = store.events(task.id).await.unwrap();
    assert!(events.iter().any(|e| e.kind == "diff"));
}

#[tokio::test]
async fn tick_cap_fails_the_task() {
    let llm = MockLlmClient::new();
    for _ in 0..6 {
        llm.push(
            "reason_tick",
            json!({"intent": "communicate", "purpose": "chat", "key_facts": []}),
        );
    }
    let tools = Arc::new(MockToolBridge::new());
    let config = CtmConfig {
        summarize_every: 100,
        ..CtmConfig::default()
    };
    let (ctm, store) = build(Arc::new(llm), tools, config);
    let task = seed(&store, "never done", 2).await;

    ctm.run_task(&task.id).await.expect("run");
    let finished = store.get_task(task.id).await.unwrap().unwrap();
    assert_eq!(finished.state, A2aTaskState::Failed);
    assert_eq!(finished.error.as_deref(), Some("tick budget"));
}

#[tokio::test]
async fn spawn_runs_in_background_until_terminal() {
    let llm = MockLlmClient::new();
    llm.push("reason_tick", json!({"intent": "check_done"}));
    llm.push(
        "audit_and_eval",
        json!({"pass": true, "score": 1.0, "gaps": []}),
    );
    let (ctm, store) = build(
        Arc::new(llm),
        Arc::new(MockToolBridge::new()),
        CtmConfig::default(),
    );
    let id = ctm
        .spawn(SpawnRequest::new("quick", "done"))
        .await
        .expect("spawn");
    for _ in 0..100 {
        let state = store.get_task(id).await.unwrap().unwrap().state;
        if state == A2aTaskState::Completed {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("task did not complete");
}
