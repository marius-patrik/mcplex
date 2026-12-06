//! Frozen harness domain types. Change `docs/CONTRACTS.md` before changing these.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Identity,
    Skill,
    Memory,
    AntiPattern,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: Uuid,
    pub kind: ArtifactKind,
    pub name: String,
    pub summary: String,
    pub content: String,
    pub xp: f32,
    pub level: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentTarget {
    LocalCtm,
    ExternalA2a { agent_card_url: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum A2aTaskState {
    Submitted,
    Working,
    InputRequired,
    Completed,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum JoinMode {
    #[default]
    All,
    Any,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtaskEdge {
    pub task_id: Uuid,
    pub depends_on: Vec<Uuid>,
    #[serde(default)]
    pub join_mode: JoinMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StmEntry {
    pub tick: u32,
    pub thought: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_summary: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PtcLanguage {
    TypeScript,
    Python,
    Rhai,
}

/// Output of `reason_tick`. Strictly cognitive intent; never user prose.
///
/// `execute_ptc` carries `script` — the one contract extension over the original
/// spec, required so a program can actually be executed. See CONTRACTS.md §8.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "intent", rename_all = "snake_case")]
pub enum ActionIntent {
    ExecutePtc {
        runtime: PtcLanguage,
        objective: String,
        required_servers: Vec<String>,
        script: String,
    },
    Communicate {
        purpose: String,
        key_facts: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface_uri: Option<String>,
    },
    SpawnPlan {
        subtasks: Vec<PlannedSubtask>,
    },
    PivotStrategy {
        why_failed: String,
        new_approach: String,
    },
    CheckDone,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedSubtask {
    pub temp_id: String,
    pub goal: String,
    pub eval_criteria: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub target_agent: AgentTarget,
    #[serde(default)]
    pub required_servers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalVerdict {
    pub pass: bool,
    pub score: f32,
    #[serde(default)]
    pub gaps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StmSummary {
    #[serde(default)]
    pub mtm: Vec<StmEntry>,
    #[serde(default)]
    pub salient: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactDraft {
    pub kind: ArtifactKind,
    pub name: String,
    pub summary: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureAnalysis {
    pub why_failed: String,
    pub anti_pattern: String,
    pub new_approach: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewind_to_tick: Option<u32>,
}

/// A tool call recorded while running a PTC program.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub name: String,
    pub args: Value,
    pub result: Value,
    pub ok: bool,
}
