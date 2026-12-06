use std::sync::Arc;

use mcp_harness::llm::MockLlmClient;
use mcp_harness::memory;
use mcp_harness::models::ArtifactKind;
use mcp_harness::store::{HarnessStore, MemHarnessStore, TaskRecord};
use serde_json::json;

#[tokio::test]
async fn working_stm_mtm_ltm_transitions() {
    let store = MemHarnessStore::new();
    let mut task = TaskRecord::new("remember the plan", "have memory", 4);

    memory::set_working(&mut task, json!({"step": 1}));
    assert_eq!(task.working_memory["step"], 1);

    memory::append_stm(&mut task, 1, "first thought", None);
    memory::append_stm(&mut task, 2, "second thought", Some("tool".to_string()));
    assert_eq!(task.stm.len(), 2);

    let client = MockLlmClient::scripted([
        (
            "summarize_stm",
            json!({
                "mtm": [{"tick": 2, "thought": "condensed"}],
                "salient": ["condensed"]
            }),
        ),
        (
            "distill_memory",
            json!({
                "drafts": [{
                    "kind": "memory",
                    "name": "plan",
                    "summary": "condensed",
                    "content": "remember it"
                }]
            }),
        ),
    ]);

    let summary = memory::summarize_stm(&mut task, &client)
        .await
        .expect("summarize");
    assert_eq!(summary.salient, vec!["condensed".to_string()]);
    assert_eq!(task.mtm.len(), 1);
    assert_eq!(task.mtm[0].thought, "condensed");

    let artifacts = memory::distill_memory(&mut task, &client, &store)
        .await
        .expect("distill");
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0].kind, ArtifactKind::Memory);
    assert_eq!(task.artifacts.len(), 1);
    assert_eq!(store.list_artifacts().await.unwrap().len(), 1);

    let hits = memory::search_ltm(&store, "remember", 5).await.unwrap();
    assert_eq!(hits.len(), 1);
}

#[tokio::test]
async fn maybe_summarize_only_on_interval() {
    let mut task = TaskRecord::new("goal", "criteria", 8);
    let client = Arc::new(MockLlmClient::scripted([(
        "summarize_stm",
        json!({"mtm": [{"tick": 1, "thought": "s"}], "salient": []}),
    )]));
    task.tick = 3;
    assert!(
        memory::maybe_summarize_stm(&mut task, client.as_ref(), 4)
            .await
            .unwrap()
            .is_none()
    );
    task.tick = 4;
    assert!(
        memory::maybe_summarize_stm(&mut task, client.as_ref(), 4)
            .await
            .unwrap()
            .is_some()
    );
}
