use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{HarnessError, Result};
pub use crate::llm::{LlmClient, LlmRequest, LlmResponse};
use crate::models::{
    ActionIntent, Artifact, ArtifactDraft, EvalVerdict, FailureAnalysis, PlannedSubtask, StmEntry,
    StmSummary,
};
use crate::tools::ToolCatalog;

fn strip_fences(content: &str) -> &str {
    let trimmed = content.trim();
    if let Some(rest) = trimmed.strip_prefix("```json") {
        return rest.strip_suffix("```").unwrap_or(rest).trim();
    }
    if let Some(rest) = trimmed.strip_prefix("```") {
        return rest.strip_suffix("```").unwrap_or(rest).trim();
    }
    trimmed
}

async fn call_json(client: &dyn LlmClient, function: &str, input: Value) -> Result<Value> {
    let response = client
        .complete(LlmRequest {
            function: function.to_string(),
            input,
            system: None,
        })
        .await?;
    let content = strip_fences(&response.content);
    if content.is_empty() {
        return Err(HarnessError::Llm(format!(
            "{function} returned empty content"
        )));
    }
    serde_json::from_str(content).map_err(HarnessError::from)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReasonTickInput {
    pub goal: String,
    pub eval_criteria: String,
    pub tick: u32,
    pub working_memory: Value,
    pub stm_tail: Vec<StmEntry>,
    pub ltm_hits: Vec<Artifact>,
    pub tool_catalog: ToolCatalog,
    pub mounted_servers: Vec<String>,
    pub failed_approaches: Vec<String>,
}

pub async fn reason_tick(client: &dyn LlmClient, input: &ReasonTickInput) -> Result<ActionIntent> {
    let value = call_json(client, "reason_tick", serde_json::to_value(input)?).await?;
    Ok(serde_json::from_value(value)?)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposeMessageInput {
    pub purpose: String,
    pub key_facts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_uri: Option<String>,
    pub locale: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TextOutput {
    text: String,
}

pub async fn compose_message(
    client: &dyn LlmClient,
    input: &ComposeMessageInput,
) -> Result<String> {
    let value = call_json(client, "compose_message", serde_json::to_value(input)?).await?;
    let output: TextOutput = serde_json::from_value(value)?;
    Ok(output.text)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditAndEvalInput {
    pub goal: String,
    pub eval_criteria: String,
    pub stm: Vec<StmEntry>,
    pub artifacts: Vec<Artifact>,
    pub last_action: Value,
    pub tool_results: Value,
}

pub async fn audit_and_eval(
    client: &dyn LlmClient,
    input: &AuditAndEvalInput,
) -> Result<EvalVerdict> {
    let value = call_json(client, "audit_and_eval", serde_json::to_value(input)?).await?;
    Ok(serde_json::from_value(value)?)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanSubtasksInput {
    pub goal: String,
    pub eval_criteria: String,
    pub tool_catalog: ToolCatalog,
    pub constraints: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SubtasksOutput {
    #[serde(default)]
    subtasks: Vec<PlannedSubtask>,
}

pub async fn plan_subtasks(
    client: &dyn LlmClient,
    input: &PlanSubtasksInput,
) -> Result<Vec<PlannedSubtask>> {
    let value = call_json(client, "plan_subtasks", serde_json::to_value(input)?).await?;
    let output: SubtasksOutput = serde_json::from_value(value)?;
    Ok(output.subtasks)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummarizeStmInput {
    pub stm: Vec<StmEntry>,
    pub prior_mtm: Vec<StmEntry>,
}

pub async fn summarize_stm(
    client: &dyn LlmClient,
    input: &SummarizeStmInput,
) -> Result<StmSummary> {
    let value = call_json(client, "summarize_stm", serde_json::to_value(input)?).await?;
    Ok(serde_json::from_value(value)?)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DistillMemoryInput {
    pub mtm: Vec<StmEntry>,
    pub outcome: String,
    pub existing_artifacts: Vec<Artifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DraftsOutput {
    #[serde(default)]
    drafts: Vec<ArtifactDraft>,
}

pub async fn distill_memory(
    client: &dyn LlmClient,
    input: &DistillMemoryInput,
) -> Result<Vec<ArtifactDraft>> {
    let value = call_json(client, "distill_memory", serde_json::to_value(input)?).await?;
    let output: DraftsOutput = serde_json::from_value(value)?;
    Ok(output.drafts)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyzeFailureInput {
    pub failed_approach: String,
    pub stm: Vec<StmEntry>,
    pub tool_errors: Vec<String>,
    pub eval_gaps: Vec<String>,
}

pub async fn analyze_failure(
    client: &dyn LlmClient,
    input: &AnalyzeFailureInput,
) -> Result<FailureAnalysis> {
    let value = call_json(client, "analyze_failure", serde_json::to_value(input)?).await?;
    Ok(serde_json::from_value(value)?)
}
