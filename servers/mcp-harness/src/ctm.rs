use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::cancel::CancelToken;
use crate::error::{HarnessError, Result};
use crate::event::EventHub;
use crate::llm::LlmClient;
use crate::llm_fns::{
    self, AnalyzeFailureInput, AuditAndEvalInput, ComposeMessageInput, ReasonTickInput,
};
use crate::memory;
use crate::models::{A2aTaskState, ActionIntent, Artifact, ArtifactKind, JoinMode, PlannedSubtask};
use crate::ptc::PtcSet;
use crate::scheduler::{Scheduler, SubtaskExecutor, SubtaskResult};
use crate::store::{DEFAULT_MAX_TICKS, HarnessStore, NewTaskEvent, TaskEvent, TaskRecord};
use crate::tools::{ToolBridge, ToolCatalog, catalog_from_bridge};

#[derive(Debug, Clone)]
pub struct CtmConfig {
    pub max_ticks: u32,
    pub summarize_every: u32,
    pub stm_tail: usize,
    pub ptc_timeout: Duration,
}

impl Default for CtmConfig {
    fn default() -> Self {
        Self {
            max_ticks: DEFAULT_MAX_TICKS,
            summarize_every: 4,
            stm_tail: 8,
            ptc_timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpawnRequest {
    pub goal: String,
    pub eval_criteria: String,
    pub target: Option<crate::models::AgentTarget>,
    pub required_servers: Vec<String>,
    pub max_ticks: Option<u32>,
    pub parent: Option<Uuid>,
    pub metadata: Value,
}

impl SpawnRequest {
    pub fn new(goal: impl Into<String>, eval_criteria: impl Into<String>) -> Self {
        Self {
            goal: goal.into(),
            eval_criteria: eval_criteria.into(),
            target: None,
            required_servers: Vec::new(),
            max_ticks: None,
            parent: None,
            metadata: Value::Object(Default::default()),
        }
    }
}

pub struct Ctm {
    pub store: Arc<dyn HarnessStore>,
    pub hub: EventHub,
    pub llm: Arc<dyn LlmClient>,
    pub tools: Arc<dyn ToolBridge>,
    pub ptc: Arc<PtcSet>,
    pub scheduler: Arc<Scheduler>,
    pub config: CtmConfig,
    cancels: Mutex<HashMap<Uuid, CancelToken>>,
    this: Weak<Ctm>,
}

impl Ctm {
    pub fn new(
        store: Arc<dyn HarnessStore>,
        hub: EventHub,
        llm: Arc<dyn LlmClient>,
        tools: Arc<dyn ToolBridge>,
        config: CtmConfig,
    ) -> Arc<Self> {
        Arc::new_cyclic(|this| {
            let ptc = Arc::new(PtcSet::new(tools.clone(), config.ptc_timeout));
            let scheduler = Arc::new(Scheduler::new(store.clone(), hub.clone()));
            Self {
                store,
                hub,
                llm,
                tools,
                ptc,
                scheduler,
                config,
                cancels: Mutex::new(HashMap::new()),
                this: this.clone(),
            }
        })
    }

    pub async fn migrate(&self) -> Result<()> {
        self.store.migrate().await
    }

    async fn emit(&self, task_id: Uuid, tick: u32, kind: &str, payload: Value) -> Result<()> {
        let event = NewTaskEvent {
            task_id,
            kind: kind.to_string(),
            tick,
            payload,
        };
        let seq_id = self.store.append_event(&event).await?;
        self.hub.publish(TaskEvent {
            seq_id,
            task_id,
            kind: event.kind,
            tick,
            payload: event.payload,
            created_at: chrono::Utc::now(),
        });
        Ok(())
    }

    pub async fn spawn(self: &Arc<Self>, request: SpawnRequest) -> Result<Uuid> {
        let max_ticks = request.max_ticks.unwrap_or(self.config.max_ticks);
        let mut task = TaskRecord::new(request.goal, request.eval_criteria, max_ticks);
        task.parent = request.parent;
        if let Some(target) = request.target {
            task.target = target;
        }
        task.required_servers = request.required_servers;
        task.metadata = request.metadata;
        self.store.create_task(&task).await?;
        self.emit(
            task.id,
            0,
            "status",
            serde_json::json!({"state": "submitted", "tick": 0}),
        )
        .await?;
        let this = self.clone();
        let id = task.id;
        tokio::spawn(async move {
            if let Err(error) = this.run_task(&id).await {
                tracing::warn!(%id, %error, "ctm task failed to run");
            }
        });
        Ok(id)
    }

    pub async fn status(&self, id: Uuid) -> Result<Option<(A2aTaskState, u32)>> {
        Ok(self
            .store
            .get_task(id)
            .await?
            .map(|task| (task.state, task.tick)))
    }

    pub async fn cancel(&self, id: Uuid) -> Result<bool> {
        if let Some(token) = self.cancels.lock().expect("cancels lock").get(&id) {
            token.cancel();
        }
        let Some(mut task) = self.store.get_task(id).await? else {
            return Ok(false);
        };
        if matches!(
            task.state,
            A2aTaskState::Completed | A2aTaskState::Failed | A2aTaskState::Canceled
        ) {
            return Ok(true);
        }
        task.state = A2aTaskState::Canceled;
        task.touch();
        self.store.put_task(&task).await?;
        self.emit(
            id,
            task.tick,
            "status",
            serde_json::json!({"state": "canceled", "tick": task.tick}),
        )
        .await?;
        Ok(true)
    }

    pub async fn rewind(&self, id: Uuid, to_tick: u32) -> Result<bool> {
        let Some(mut task) = self.store.get_task(id).await? else {
            return Ok(false);
        };
        let before = serde_json::to_value(&task)?;
        if !task.restore_checkpoint(to_tick) {
            return Err(HarnessError::Invalid(format!(
                "no checkpoint at or before tick {to_tick}"
            )));
        }
        task.state = A2aTaskState::Working;
        task.error = None;
        task.touch();
        let after = serde_json::to_value(&task)?;
        let patch = json_patch::diff(&before, &after);
        self.store.put_task(&task).await?;
        self.emit(
            id,
            task.tick,
            "diff",
            serde_json::json!({"patch": serde_json::to_value(patch)?}),
        )
        .await?;
        Ok(true)
    }

    async fn persist(&self, task: &TaskRecord) -> Result<()> {
        self.store.put_task(task).await
    }

    async fn emit_status(&self, task: &TaskRecord) -> Result<()> {
        self.emit(
            task.id,
            task.tick,
            "status",
            serde_json::json!({
                "state": state_name(task.state),
                "tick": task.tick,
                "error": task.error,
            }),
        )
        .await
    }

    async fn fail(&self, task: &mut TaskRecord, reason: impl Into<String>) -> Result<()> {
        task.state = A2aTaskState::Failed;
        task.error = Some(reason.into());
        task.touch();
        self.persist(task).await?;
        self.emit_status(task).await?;
        self.emit(
            task.id,
            task.tick,
            "failed",
            serde_json::json!({"error": task.error}),
        )
        .await?;
        Ok(())
    }

    async fn persist_artifact(
        &self,
        task: &mut TaskRecord,
        kind: ArtifactKind,
        name: String,
        summary: String,
        content: String,
    ) -> Result<Artifact> {
        let artifact = Artifact {
            id: Uuid::new_v4(),
            kind,
            name,
            summary,
            content,
            xp: 0.0,
            level: 0,
        };
        self.store.put_artifact(&artifact).await?;
        task.artifacts.push(artifact.id);
        self.emit(
            task.id,
            task.tick,
            "artifact",
            serde_json::to_value(&artifact)?,
        )
        .await?;
        Ok(artifact)
    }

    async fn build_catalog(&self) -> ToolCatalog {
        catalog_from_bridge(self.tools.as_ref()).await
    }

    pub async fn run_task(self: &Arc<Self>, id: &Uuid) -> Result<()> {
        let Some(mut task) = self.store.get_task(*id).await? else {
            return Err(HarnessError::NotFound(format!("task {id}")));
        };
        if matches!(
            task.state,
            A2aTaskState::Completed | A2aTaskState::Failed | A2aTaskState::Canceled
        ) {
            return Ok(());
        }

        let token = CancelToken::new();
        self.cancels
            .lock()
            .expect("cancels lock")
            .insert(*id, token.clone());

        task.state = A2aTaskState::Working;
        task.touch();
        task.checkpoint();
        self.persist(&task).await?;
        self.emit_status(&task).await?;

        let catalog = self.build_catalog().await;
        let mut iterations: u32 = 0;
        let iteration_cap = task.max_ticks.saturating_mul(4).max(task.max_ticks);

        while task.tick < task.max_ticks {
            if token.is_cancelled() {
                task.state = A2aTaskState::Canceled;
                task.touch();
                self.persist(&task).await?;
                self.emit_status(&task).await?;
                self.cancels.lock().expect("cancels lock").remove(id);
                return Ok(());
            }
            iterations += 1;
            if iterations > iteration_cap {
                self.fail(&mut task, "tick budget").await?;
                self.cancels.lock().expect("cancels lock").remove(id);
                return Ok(());
            }

            let ltm_hits = memory::search_ltm(self.store.as_ref(), &task.goal, 5)
                .await
                .unwrap_or_default();
            let input = ReasonTickInput {
                goal: task.goal.clone(),
                eval_criteria: task.eval_criteria.clone(),
                tick: task.tick,
                working_memory: task.working_memory.clone(),
                stm_tail: task.stm_tail(self.config.stm_tail),
                ltm_hits,
                tool_catalog: catalog.clone(),
                mounted_servers: task.required_servers.clone(),
                failed_approaches: task.failed_approaches.clone(),
            };

            let intent = match llm_fns::reason_tick(self.llm.as_ref(), &input).await {
                Ok(intent) => intent,
                Err(error) => {
                    self.fail(&mut task, format!("reason_tick: {error}"))
                        .await?;
                    self.cancels.lock().expect("cancels lock").remove(id);
                    return Ok(());
                }
            };
            let tick = task.tick;
            self.emit(
                task.id,
                tick,
                "thought",
                serde_json::json!({"tick": tick, "intent": &intent}),
            )
            .await?;

            let mut done = false;
            let last_action = serde_json::to_value(&intent)?;
            let mut tool_results = Value::Null;

            match intent {
                ActionIntent::ExecutePtc {
                    runtime,
                    objective,
                    script,
                    ..
                } => match self.ptc.run_for(runtime, &script, &catalog).await {
                    Ok(outcome) => {
                        tool_results = outcome.value.clone();
                        if let Some(error) = &outcome.error {
                            memory::append_stm(
                                &mut task,
                                tick,
                                format!("ptc {objective}: {error}"),
                                Some(error.clone()),
                            );
                        } else {
                            memory::append_stm(
                                &mut task,
                                tick,
                                format!("ptc {objective}"),
                                Some(outcome.value.to_string()),
                            );
                        }
                        self.emit(
                            task.id,
                            tick,
                            "tool_call",
                            serde_json::json!({
                                "objective": objective,
                                "calls": outcome.tool_calls,
                                "value": outcome.value,
                                "error": outcome.error,
                            }),
                        )
                        .await?;
                        memory::set_working(
                            &mut task,
                            serde_json::json!({
                                "last_value": outcome.value,
                                "tool_calls": outcome.tool_calls,
                            }),
                        );
                    }
                    Err(error) => {
                        let message = error.to_string();
                        tool_results = serde_json::json!({"error": message});
                        memory::append_stm(
                            &mut task,
                            tick,
                            format!("ptc {objective}: {message}"),
                            Some(message.clone()),
                        );
                        self.emit(
                            task.id,
                            tick,
                            "tool_call",
                            serde_json::json!({"objective": objective, "error": message}),
                        )
                        .await?;
                    }
                },
                ActionIntent::Communicate {
                    purpose,
                    key_facts,
                    surface_uri,
                } => {
                    let text = llm_fns::compose_message(
                        self.llm.as_ref(),
                        &ComposeMessageInput {
                            purpose: purpose.clone(),
                            key_facts: key_facts.clone(),
                            surface_uri: surface_uri.clone(),
                            locale: "en".to_string(),
                        },
                    )
                    .await
                    .unwrap_or_default();
                    let args = serde_json::json!({
                        "purpose": purpose,
                        "key_facts": key_facts,
                        "surface_uri": surface_uri,
                    });
                    tool_results = self
                        .tools
                        .call("ui.converse", args)
                        .await
                        .unwrap_or(Value::Null);
                    memory::append_stm(&mut task, tick, text, Some("ui.converse".to_string()));
                }
                ActionIntent::SpawnPlan { subtasks } => {
                    let executor: Arc<dyn SubtaskExecutor> = Arc::new(LocalExecutor {
                        ctm: self.this.clone(),
                    });
                    let results = self
                        .scheduler
                        .run_plan(task.id, tick, subtasks, executor, &token)
                        .await;
                    match results {
                        Ok(results) => {
                            tool_results = serde_json::to_value(&results)?;
                            let summary = format!("{} subtasks joined", results.len());
                            memory::append_stm(&mut task, tick, "spawn_plan", Some(summary));
                        }
                        Err(error) => {
                            tool_results = serde_json::json!({"error": error.to_string()});
                            memory::append_stm(
                                &mut task,
                                tick,
                                "spawn_plan",
                                Some(error.to_string()),
                            );
                        }
                    }
                }
                ActionIntent::PivotStrategy {
                    why_failed,
                    new_approach,
                } => {
                    let before = serde_json::to_value(&task)?;
                    let hash = failed_hash(&why_failed, &task)?;
                    let target = task.tick.saturating_sub(1);
                    task.restore_checkpoint(target);
                    if !task.failed_approaches.contains(&hash) {
                        task.failed_approaches.push(hash);
                    }
                    let after = serde_json::to_value(&task)?;
                    let patch = json_patch::diff(&before, &after);
                    self.emit(
                        task.id,
                        tick,
                        "diff",
                        serde_json::json!({"patch": serde_json::to_value(patch)?}),
                    )
                    .await?;
                    self.persist_artifact(
                        &mut task,
                        ArtifactKind::AntiPattern,
                        "anti-pattern".to_string(),
                        why_failed.clone(),
                        why_failed.clone(),
                    )
                    .await?;
                    memory::append_stm(&mut task, tick, new_approach, None);
                }
                ActionIntent::CheckDone => {
                    let verdict = match llm_fns::audit_and_eval(
                        self.llm.as_ref(),
                        &AuditAndEvalInput {
                            goal: task.goal.clone(),
                            eval_criteria: task.eval_criteria.clone(),
                            stm: task.stm.clone(),
                            artifacts: self.store.list_artifacts().await.unwrap_or_default(),
                            last_action: last_action.clone(),
                            tool_results: tool_results.clone(),
                        },
                    )
                    .await
                    {
                        Ok(verdict) => verdict,
                        Err(error) => {
                            self.fail(&mut task, format!("audit_and_eval: {error}"))
                                .await?;
                            self.cancels.lock().expect("cancels lock").remove(id);
                            return Ok(());
                        }
                    };
                    self.emit(task.id, tick, "eval", serde_json::to_value(&verdict)?)
                        .await?;
                    if verdict.pass {
                        if let Err(error) = memory::distill_memory(
                            &mut task,
                            self.llm.as_ref(),
                            self.store.as_ref(),
                        )
                        .await
                        {
                            tracing::warn!(%id, %error, "distill_memory failed");
                        }
                        task.state = A2aTaskState::Completed;
                        task.touch();
                        self.persist(&task).await?;
                        self.emit_status(&task).await?;
                        self.emit(
                            task.id,
                            tick,
                            "completed",
                            serde_json::json!({"summary": task.goal, "score": verdict.score}),
                        )
                        .await?;
                        done = true;
                    } else {
                        memory::append_stm(
                            &mut task,
                            tick,
                            format!("eval failed: {}", verdict.gaps.join("; ")),
                            verdict.next_hint.clone(),
                        );
                        let analysis = llm_fns::analyze_failure(
                            self.llm.as_ref(),
                            &AnalyzeFailureInput {
                                failed_approach: verdict.gaps.join("; "),
                                stm: task.stm.clone(),
                                tool_errors: Vec::new(),
                                eval_gaps: verdict.gaps.clone(),
                            },
                        )
                        .await;
                        let before = serde_json::to_value(&task)?;
                        match analysis {
                            Ok(analysis) => {
                                let hash = failed_hash(&analysis.why_failed, &task)?;
                                let rewind_to = analysis
                                    .rewind_to_tick
                                    .unwrap_or_else(|| task.tick.saturating_sub(1));
                                task.restore_checkpoint(rewind_to);
                                if !task.failed_approaches.contains(&hash) {
                                    task.failed_approaches.push(hash);
                                }
                                let after = serde_json::to_value(&task)?;
                                let patch = json_patch::diff(&before, &after);
                                self.emit(
                                    task.id,
                                    tick,
                                    "diff",
                                    serde_json::json!({"patch": serde_json::to_value(patch)?}),
                                )
                                .await?;
                                self.persist_artifact(
                                    &mut task,
                                    ArtifactKind::AntiPattern,
                                    "anti-pattern".to_string(),
                                    analysis.anti_pattern.clone(),
                                    serde_json::to_string(&analysis)?,
                                )
                                .await?;
                                memory::append_stm(&mut task, tick, analysis.new_approach, None);
                            }
                            Err(error) => {
                                self.fail(&mut task, format!("analyze_failure: {error}"))
                                    .await?;
                                self.cancels.lock().expect("cancels lock").remove(id);
                                return Ok(());
                            }
                        }
                    }
                }
            }

            if let Value::Object(map) = &mut task.working_memory {
                map.insert("last_tool_result".to_string(), tool_results);
            }

            if done {
                self.cancels.lock().expect("cancels lock").remove(id);
                return Ok(());
            }

            task.tick = task.tick.saturating_add(1);
            if let Ok(Some(summary)) = memory::maybe_summarize_stm(
                &mut task,
                self.llm.as_ref(),
                self.config.summarize_every,
            )
            .await
            {
                self.emit(task.id, task.tick, "mtm", serde_json::to_value(summary)?)
                    .await?;
            }
            task.checkpoint();
            task.touch();
            self.persist(&task).await?;
            self.emit_status(&task).await?;
        }

        if !matches!(
            task.state,
            A2aTaskState::Completed | A2aTaskState::Failed | A2aTaskState::Canceled
        ) {
            if token.is_cancelled() {
                task.state = A2aTaskState::Canceled;
                task.touch();
                self.persist(&task).await?;
                self.emit_status(&task).await?;
            } else {
                self.fail(&mut task, "tick budget").await?;
            }
        }
        self.cancels.lock().expect("cancels lock").remove(id);
        Ok(())
    }
}

fn state_name(state: A2aTaskState) -> &'static str {
    match state {
        A2aTaskState::Submitted => "submitted",
        A2aTaskState::Working => "working",
        A2aTaskState::InputRequired => "input-required",
        A2aTaskState::Completed => "completed",
        A2aTaskState::Failed => "failed",
        A2aTaskState::Canceled => "canceled",
    }
}

fn failed_hash(why_failed: &str, task: &TaskRecord) -> Result<String> {
    let state = serde_json::to_string(&task.state)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(why_failed.as_bytes());
    hasher.update(state.as_bytes());
    Ok(hasher.finalize().to_hex().to_string())
}

/// Runs local CTM children in-process and delegates external A2A children.
struct LocalExecutor {
    ctm: Weak<Ctm>,
}

#[async_trait]
impl SubtaskExecutor for LocalExecutor {
    async fn execute(&self, subtask: &PlannedSubtask, token: CancelToken) -> Result<SubtaskResult> {
        if token.is_cancelled() {
            return Ok(SubtaskResult {
                temp_id: subtask.temp_id.clone(),
                ok: false,
                output: Value::Null,
                error: Some("cancelled".to_string()),
            });
        }
        match &subtask.target_agent {
            crate::models::AgentTarget::LocalCtm => {
                let ctm = self
                    .ctm
                    .upgrade()
                    .ok_or_else(|| HarnessError::Ptc("harness dropped".to_string()))?;
                let mut child = TaskRecord::new(
                    subtask.goal.clone(),
                    subtask.eval_criteria.clone(),
                    ctm.config.max_ticks,
                );
                child.required_servers = subtask.required_servers.clone();
                child.target = subtask.target_agent.clone();
                child.metadata = serde_json::json!({"temp_id": subtask.temp_id});
                ctm.store.create_task(&child).await?;
                let child_id = child.id;
                let run_result = {
                    let run = ctm.run_task(&child_id);
                    tokio::pin!(run);
                    tokio::select! {
                        result = &mut run => Some(result),
                        _ = token.cancelled() => None,
                    }
                };
                match run_result {
                    Some(result) => {
                        result?;
                    }
                    None => {
                        ctm.cancel(child_id).await?;
                        return Ok(SubtaskResult {
                            temp_id: subtask.temp_id.clone(),
                            ok: false,
                            output: Value::Null,
                            error: Some("cancelled".to_string()),
                        });
                    }
                }
                let finished = ctm.store.get_task(child_id).await?;
                let (ok, output, error) = match finished {
                    Some(task) if task.state == A2aTaskState::Completed => (
                        true,
                        serde_json::json!({"task_id": child_id, "goal": task.goal}),
                        None,
                    ),
                    Some(task) => (
                        false,
                        Value::Null,
                        Some(
                            task.error
                                .unwrap_or_else(|| state_name(task.state).to_string()),
                        ),
                    ),
                    None => (false, Value::Null, Some("child missing".to_string())),
                };
                Ok(SubtaskResult {
                    temp_id: subtask.temp_id.clone(),
                    ok,
                    output,
                    error,
                })
            }
            crate::models::AgentTarget::ExternalA2a { agent_card_url } => {
                crate::a2a::delegate_remote(
                    agent_card_url,
                    &subtask.goal,
                    &subtask.eval_criteria,
                    &token,
                )
                .await
                .map(|value| SubtaskResult {
                    temp_id: subtask.temp_id.clone(),
                    ok: true,
                    output: value,
                    error: None,
                })
                .or_else(|error| {
                    Ok(SubtaskResult {
                        temp_id: subtask.temp_id.clone(),
                        ok: false,
                        output: Value::Null,
                        error: Some(error.to_string()),
                    })
                })
            }
        }
    }
}

/// Public helper so tests and callers can build the default join mode for a
/// plan wave without depending on `JoinMode` internals.
pub fn default_join_mode() -> JoinMode {
    JoinMode::All
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskStatus {
    pub task_id: Uuid,
    pub state: A2aTaskState,
    pub tick: u32,
}
