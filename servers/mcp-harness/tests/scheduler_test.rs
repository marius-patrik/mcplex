use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use mcp_harness::cancel::CancelToken;
use mcp_harness::error::Result;
use mcp_harness::event::EventHub;
use mcp_harness::models::{AgentTarget, JoinMode, PlannedSubtask};
use mcp_harness::scheduler::{Scheduler, SubtaskExecutor, SubtaskResult};
use mcp_harness::store::{HarnessStore, MemHarnessStore};
use uuid::Uuid;

struct DelayExecutor {
    cancelled: Arc<AtomicBool>,
}

#[async_trait]
impl SubtaskExecutor for DelayExecutor {
    async fn execute(&self, subtask: &PlannedSubtask, token: CancelToken) -> Result<SubtaskResult> {
        let delay = if subtask.temp_id == "fast" {
            Duration::from_millis(10)
        } else {
            Duration::from_millis(300)
        };
        tokio::select! {
            _ = tokio::time::sleep(delay) => Ok(SubtaskResult {
                temp_id: subtask.temp_id.clone(),
                ok: true,
                output: serde_json::json!({"done": subtask.temp_id}),
                error: None,
            }),
            _ = token.cancelled() => {
                self.cancelled.store(true, Ordering::SeqCst);
                Ok(SubtaskResult {
                    temp_id: subtask.temp_id.clone(),
                    ok: false,
                    output: serde_json::Value::Null,
                    error: Some("cancelled".to_string()),
                })
            }
        }
    }
}

fn subtask(id: &str) -> PlannedSubtask {
    PlannedSubtask {
        temp_id: id.to_string(),
        goal: format!("goal {id}"),
        eval_criteria: "done".to_string(),
        depends_on: Vec::new(),
        target_agent: AgentTarget::LocalCtm,
        required_servers: Vec::new(),
    }
}

#[tokio::test]
async fn join_all_waits_for_every_child() {
    let store: Arc<dyn HarnessStore> = Arc::new(MemHarnessStore::new());
    let scheduler = Scheduler::new(store.clone(), EventHub::new());
    let executor = Arc::new(DelayExecutor {
        cancelled: Arc::new(AtomicBool::new(false)),
    });
    let parent = Uuid::new_v4();
    let token = CancelToken::new();
    let results = scheduler
        .run_group(
            parent,
            1,
            vec![subtask("a"), subtask("b"), subtask("c")],
            JoinMode::All,
            executor,
            &token,
        )
        .await
        .expect("run all");

    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|r| r.ok));
    let events = store.events(parent).await.unwrap();
    assert!(events.iter().any(|e| e.kind == "subtask_spawned"));
    assert!(events.iter().any(|e| e.kind == "subtask_completed"));
}

#[tokio::test]
async fn join_any_returns_first_success_and_cancels_rest() {
    let store: Arc<dyn HarnessStore> = Arc::new(MemHarnessStore::new());
    let scheduler = Scheduler::new(store, EventHub::new());
    let cancelled = Arc::new(AtomicBool::new(false));
    let executor = Arc::new(DelayExecutor {
        cancelled: cancelled.clone(),
    });
    let token = CancelToken::new();
    let started = Instant::now();
    let results = scheduler
        .run_group(
            Uuid::new_v4(),
            1,
            vec![subtask("slow"), subtask("fast")],
            JoinMode::Any,
            executor,
            &token,
        )
        .await
        .expect("run any");

    assert!(started.elapsed() < Duration::from_millis(250));
    assert!(results.iter().any(|r| r.ok && r.temp_id == "fast"));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        cancelled.load(Ordering::SeqCst),
        "slow child was not cancelled"
    );
}
