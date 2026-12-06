use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::cancel::CancelToken;
use crate::error::Result;
use crate::event::EventHub;
use crate::models::{JoinMode, PlannedSubtask};
use crate::store::{HarnessStore, NewTaskEvent};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtaskResult {
    pub temp_id: String,
    pub ok: bool,
    pub output: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[async_trait]
pub trait SubtaskExecutor: Send + Sync {
    async fn execute(&self, subtask: &PlannedSubtask, token: CancelToken) -> Result<SubtaskResult>;
}

pub struct Scheduler {
    store: Arc<dyn HarnessStore>,
    hub: EventHub,
}

impl Scheduler {
    pub fn new(store: Arc<dyn HarnessStore>, hub: EventHub) -> Self {
        Self { store, hub }
    }

    async fn emit(&self, task_id: Uuid, tick: u32, kind: &str, payload: Value) -> Result<()> {
        let event = NewTaskEvent {
            task_id,
            kind: kind.to_string(),
            tick,
            payload,
        };
        let seq_id = self.store.append_event(&event).await?;
        self.hub.publish(crate::store::TaskEvent {
            seq_id,
            task_id,
            kind: event.kind,
            tick,
            payload: event.payload,
            created_at: chrono::Utc::now(),
        });
        Ok(())
    }

    /// Run one wave of siblings with `join_mode`. `all` waits for every child;
    /// `any` returns on the first success and cancels the remaining children.
    pub async fn run_group(
        &self,
        parent_task_id: Uuid,
        tick: u32,
        subtasks: Vec<PlannedSubtask>,
        join_mode: JoinMode,
        executor: Arc<dyn SubtaskExecutor>,
        token: &CancelToken,
    ) -> Result<Vec<SubtaskResult>> {
        if subtasks.is_empty() {
            return Ok(Vec::new());
        }

        for subtask in &subtasks {
            self.emit(
                parent_task_id,
                tick,
                "subtask_spawned",
                serde_json::json!({
                    "temp_id": subtask.temp_id,
                    "goal": subtask.goal,
                }),
            )
            .await?;
        }

        let results = match join_mode {
            JoinMode::All => {
                let mut futures = Vec::new();
                for subtask in subtasks {
                    let child = token.child();
                    let executor = executor.clone();
                    futures.push(async move { executor.execute(&subtask, child).await });
                }
                futures::future::join_all(futures)
                    .await
                    .into_iter()
                    .map(|result| match result {
                        Ok(value) => value,
                        Err(error) => SubtaskResult {
                            temp_id: "unknown".to_string(),
                            ok: false,
                            output: Value::Null,
                            error: Some(error.to_string()),
                        },
                    })
                    .collect()
            }
            JoinMode::Any => {
                let mut pending = FuturesUnordered::new();
                let mut tokens = Vec::new();
                for subtask in subtasks {
                    let child = token.child();
                    tokens.push(child.clone());
                    let executor = executor.clone();
                    let temp_id = subtask.temp_id.clone();
                    pending.push(tokio::spawn(async move {
                        let result = executor.execute(&subtask, child).await;
                        (temp_id, result)
                    }));
                }

                let mut collected = Vec::new();
                let mut found = None;
                while let Some(joined) = pending.next().await {
                    let (temp_id, result) = match joined {
                        Ok(pair) => pair,
                        Err(error) => {
                            collected.push(SubtaskResult {
                                temp_id: "unknown".to_string(),
                                ok: false,
                                output: Value::Null,
                                error: Some(error.to_string()),
                            });
                            continue;
                        }
                    };
                    match result {
                        Ok(value) if value.ok => {
                            found = Some(value);
                            break;
                        }
                        Ok(value) => collected.push(value),
                        Err(error) => collected.push(SubtaskResult {
                            temp_id,
                            ok: false,
                            output: Value::Null,
                            error: Some(error.to_string()),
                        }),
                    }
                }
                for cancel in &tokens {
                    cancel.cancel();
                }
                if let Some(value) = found {
                    collected.push(value);
                }
                collected
            }
        };

        for result in &results {
            self.emit(
                parent_task_id,
                tick,
                "subtask_completed",
                serde_json::to_value(result)?,
            )
            .await?;
        }
        Ok(results)
    }

    /// DAG form: nodes become ready once their declared dependencies are done.
    /// Each ready wave is run with `JoinMode::All`, so dependency ordering is
    /// preserved regardless of how siblings finish.
    pub async fn run_plan(
        &self,
        parent_task_id: Uuid,
        tick: u32,
        subtasks: Vec<PlannedSubtask>,
        executor: Arc<dyn SubtaskExecutor>,
        token: &CancelToken,
    ) -> Result<Vec<SubtaskResult>> {
        let mut by_id: HashMap<String, PlannedSubtask> = HashMap::new();
        for subtask in &subtasks {
            by_id.insert(subtask.temp_id.clone(), subtask.clone());
        }
        let mut done: HashSet<String> = HashSet::new();
        let mut results = Vec::new();
        let mut remaining: HashSet<String> = by_id.keys().cloned().collect();

        while !remaining.is_empty() {
            if token.is_cancelled() {
                break;
            }
            let ready: Vec<PlannedSubtask> = remaining
                .iter()
                .filter_map(|id| by_id.get(id))
                .filter(|subtask| subtask.depends_on.iter().all(|dep| done.contains(dep)))
                .cloned()
                .collect();
            if ready.is_empty() {
                // A dependency cycle or unknown node: run what is left so the
                // caller still gets a deterministic result.
                let leftovers: Vec<PlannedSubtask> = remaining
                    .iter()
                    .filter_map(|id| by_id.get(id))
                    .cloned()
                    .collect();
                let wave = self
                    .run_group(
                        parent_task_id,
                        tick,
                        leftovers,
                        JoinMode::All,
                        executor.clone(),
                        token,
                    )
                    .await?;
                results.extend(wave);
                break;
            }
            for subtask in &ready {
                remaining.remove(&subtask.temp_id);
                done.insert(subtask.temp_id.clone());
            }
            let wave = self
                .run_group(
                    parent_task_id,
                    tick,
                    ready,
                    JoinMode::All,
                    executor.clone(),
                    token,
                )
                .await?;
            results.extend(wave);
        }
        Ok(results)
    }
}
