use std::sync::Arc;
use std::time::Duration;

use mcp_harness::a2a;
use mcp_harness::ctm::{Ctm, CtmConfig};
use mcp_harness::event::EventHub;
use mcp_harness::llm::{LlmClient, MockLlmClient};
use mcp_harness::models::{A2aTaskState, Artifact, ArtifactKind};
use mcp_harness::store::{HarnessStore, MemHarnessStore, NewTaskEvent, TaskRecord};
use mcp_harness::tools::MockToolBridge;
use serde_json::{Value, json};
use uuid::Uuid;

fn build_ctm() -> Arc<Ctm> {
    let store: Arc<dyn HarnessStore> = Arc::new(MemHarnessStore::new());
    let llm: Arc<dyn LlmClient> = Arc::new(MockLlmClient::new());
    Ctm::new(
        store,
        EventHub::new(),
        llm,
        Arc::new(MockToolBridge::new()),
        CtmConfig {
            summarize_every: 100,
            ..CtmConfig::default()
        },
    )
}

async fn start_server(ctm: Arc<Ctm>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let app = a2a::router(ctm, port);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{port}")
}

#[tokio::test]
async fn agent_card_and_task_lifecycle() {
    let ctm = build_ctm();
    let base = start_server(ctm.clone()).await;
    let client = reqwest::Client::new();

    let card: Value = client
        .get(format!("{base}/.well-known/agent-card.json"))
        .send()
        .await
        .expect("card request")
        .json()
        .await
        .expect("card json");
    assert_eq!(card["name"], "mcplex-harness");
    assert_eq!(card["capabilities"]["streaming"], true);
    assert_eq!(card["skills"][0]["id"], "ctm");

    let sent: Value = client
        .post(format!("{base}/tasks/send"))
        .json(&json!({
            "message": {"role": "user", "parts": [{"type": "text", "text": "do it"}]},
            "metadata": {"goal": "do it", "eval_criteria": "done"}
        }))
        .send()
        .await
        .expect("send")
        .json()
        .await
        .expect("send json");
    let id = sent["id"].as_str().expect("task id").to_string();

    let mut state = String::new();
    for _ in 0..100 {
        let task: Value = client
            .get(format!("{base}/tasks/{id}"))
            .send()
            .await
            .expect("get")
            .json()
            .await
            .expect("get json");
        state = task["status"]["state"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if state == "completed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(state, "completed");
}

#[tokio::test]
async fn cancel_a_running_task() {
    let ctm = build_ctm();
    let base = start_server(ctm.clone()).await;
    let mut task = TaskRecord::new("cancel me", "never", 4);
    task.state = A2aTaskState::Working;
    ctm.store.create_task(&task).await.expect("create");

    let view: Value = reqwest::Client::new()
        .post(format!("{base}/tasks/{}/cancel", task.id))
        .send()
        .await
        .expect("cancel")
        .json()
        .await
        .expect("cancel json");
    assert_eq!(view["status"]["state"], "canceled");
    assert_eq!(
        ctm.store.get_task(task.id).await.unwrap().unwrap().state,
        A2aTaskState::Canceled
    );
}

#[tokio::test]
async fn subscribe_emits_task_artifact_delta_and_status_events() {
    let ctm = build_ctm();
    let base = start_server(ctm.clone()).await;

    let artifact = Artifact {
        id: Uuid::new_v4(),
        kind: ArtifactKind::Memory,
        name: "fact".to_string(),
        summary: "a fact".to_string(),
        content: "content".to_string(),
        xp: 0.0,
        level: 0,
    };
    ctm.store.put_artifact(&artifact).await.expect("artifact");
    let mut task = TaskRecord::new("subscribe", "done", 1);
    task.state = A2aTaskState::Completed;
    task.artifacts.push(artifact.id);
    let id = task.id;
    ctm.store.create_task(&task).await.expect("create");
    ctm.store
        .append_event(&NewTaskEvent {
            task_id: id,
            kind: "thought".to_string(),
            tick: 0,
            payload: json!({"intent": "check_done"}),
        })
        .await
        .expect("event");

    let body = reqwest::Client::new()
        .get(format!("{base}/tasks/{id}/subscribe"))
        .send()
        .await
        .expect("subscribe")
        .text()
        .await
        .expect("sse body");

    assert!(body.contains("event: task"), "missing task event: {body}");
    assert!(
        body.contains("event: artifact"),
        "missing artifact event: {body}"
    );
    assert!(body.contains("event: delta"), "missing delta event: {body}");
    assert!(
        body.contains("event: status"),
        "missing status event: {body}"
    );
}

#[tokio::test]
async fn json_rpc_methods_dispatch() {
    let ctm = build_ctm();
    let base = start_server(ctm.clone()).await;
    let client = reqwest::Client::new();

    let sent: Value = client
        .post(format!("{base}/rpc"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tasks/send",
            "params": {"goal": "rpc task", "eval_criteria": "done"}
        }))
        .send()
        .await
        .expect("rpc send")
        .json()
        .await
        .expect("rpc json");
    let id = sent["result"]["id"].as_str().expect("task id").to_string();

    let got: Value = client
        .post(format!("{base}/rpc"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tasks/get",
            "params": {"id": id}
        }))
        .send()
        .await
        .expect("rpc get")
        .json()
        .await
        .expect("rpc get json");
    assert_eq!(got["id"], 2);
    assert!(got["result"]["id"].is_string());
}

#[tokio::test]
async fn remote_delegation_discovers_card_and_streams_to_completion() {
    let ctm = build_ctm();
    let base = start_server(ctm.clone()).await;
    let card_url = format!("{base}/.well-known/agent-card.json");
    let token = mcp_harness::cancel::CancelToken::new();
    let result = a2a::delegate_remote(&card_url, "remote goal", "done", &token)
        .await
        .expect("remote delegation");
    assert_eq!(result["status"]["state"], "completed");
}
