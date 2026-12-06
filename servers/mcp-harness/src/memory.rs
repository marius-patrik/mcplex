use serde_json::Value;
use uuid::Uuid;

use crate::error::Result;
use crate::llm::LlmClient;
use crate::llm_fns::{self, DistillMemoryInput, SummarizeStmInput};
use crate::models::{Artifact, StmEntry, StmSummary};
use crate::store::{HarnessStore, TaskRecord};

pub fn set_working(task: &mut TaskRecord, value: Value) {
    task.working_memory = value;
}

pub fn append_stm(
    task: &mut TaskRecord,
    tick: u32,
    thought: impl Into<String>,
    tool_summary: Option<String>,
) {
    task.push_stm(StmEntry {
        tick,
        thought: thought.into(),
        tool_summary,
    });
}

pub async fn summarize_stm(task: &mut TaskRecord, client: &dyn LlmClient) -> Result<StmSummary> {
    let summary = llm_fns::summarize_stm(
        client,
        &SummarizeStmInput {
            stm: task.stm.clone(),
            prior_mtm: task.mtm.clone(),
        },
    )
    .await?;
    if !summary.mtm.is_empty() {
        task.mtm = summary.mtm.clone();
    }
    Ok(summary)
}

pub async fn maybe_summarize_stm(
    task: &mut TaskRecord,
    client: &dyn LlmClient,
    every: u32,
) -> Result<Option<StmSummary>> {
    if every == 0 || task.tick == 0 || !task.tick.is_multiple_of(every) {
        return Ok(None);
    }
    summarize_stm(task, client).await.map(Some)
}

pub async fn distill_memory(
    task: &mut TaskRecord,
    client: &dyn LlmClient,
    store: &dyn HarnessStore,
) -> Result<Vec<Artifact>> {
    let existing = store.list_artifacts().await?;
    let memory = if task.mtm.is_empty() {
        task.stm.clone()
    } else {
        task.mtm.clone()
    };
    let drafts = llm_fns::distill_memory(
        client,
        &DistillMemoryInput {
            mtm: memory,
            outcome: format!("{:?}", task.state),
            existing_artifacts: existing,
        },
    )
    .await?;

    let mut artifacts = Vec::new();
    for draft in drafts {
        let artifact = Artifact {
            id: Uuid::new_v4(),
            kind: draft.kind,
            name: draft.name,
            summary: draft.summary,
            content: draft.content,
            xp: 0.0,
            level: 0,
        };
        store.put_artifact(&artifact).await?;
        if !task.artifacts.contains(&artifact.id) {
            task.artifacts.push(artifact.id);
        }
        artifacts.push(artifact);
    }
    Ok(artifacts)
}

pub async fn search_ltm(
    store: &dyn HarnessStore,
    query: &str,
    limit: usize,
) -> Result<Vec<Artifact>> {
    store.search_artifacts(query, limit).await
}
