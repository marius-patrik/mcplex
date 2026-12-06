use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::error::{HarnessError, Result};
use crate::models::{A2aTaskState, AgentTarget, Artifact, ArtifactKind, StmEntry};

pub const DEFAULT_MAX_TICKS: u32 = 8;
pub const STM_LIMIT: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Checkpoint {
    pub tick: u32,
    pub working_memory: Value,
    pub stm: Vec<StmEntry>,
    pub mtm: Vec<StmEntry>,
    pub failed_approaches: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: Uuid,
    pub goal: String,
    pub eval_criteria: String,
    pub state: A2aTaskState,
    pub tick: u32,
    pub max_ticks: u32,
    pub parent: Option<Uuid>,
    pub target: AgentTarget,
    pub required_servers: Vec<String>,
    pub working_memory: Value,
    pub stm: Vec<StmEntry>,
    pub mtm: Vec<StmEntry>,
    pub failed_approaches: Vec<String>,
    pub checkpoints: Vec<Checkpoint>,
    pub artifacts: Vec<Uuid>,
    pub metadata: Value,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl TaskRecord {
    pub fn new(goal: impl Into<String>, eval_criteria: impl Into<String>, max_ticks: u32) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            goal: goal.into(),
            eval_criteria: eval_criteria.into(),
            state: A2aTaskState::Submitted,
            tick: 0,
            max_ticks,
            parent: None,
            target: AgentTarget::LocalCtm,
            required_servers: Vec::new(),
            working_memory: Value::Object(Default::default()),
            stm: Vec::new(),
            mtm: Vec::new(),
            failed_approaches: Vec::new(),
            checkpoints: Vec::new(),
            artifacts: Vec::new(),
            metadata: Value::Object(Default::default()),
            error: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn touch(&mut self) {
        self.updated_at = Utc::now();
    }

    pub fn push_stm(&mut self, entry: StmEntry) {
        self.stm.push(entry);
        if self.stm.len() > STM_LIMIT {
            let excess = self.stm.len() - STM_LIMIT;
            self.stm.drain(0..excess);
        }
    }

    pub fn checkpoint(&mut self) {
        let checkpoint = Checkpoint {
            tick: self.tick,
            working_memory: self.working_memory.clone(),
            stm: self.stm.clone(),
            mtm: self.mtm.clone(),
            failed_approaches: self.failed_approaches.clone(),
        };
        self.checkpoints.retain(|c| c.tick != checkpoint.tick);
        self.checkpoints.push(checkpoint);
    }

    pub fn restore_checkpoint(&mut self, to_tick: u32) -> bool {
        let found = self
            .checkpoints
            .iter()
            .filter(|c| c.tick <= to_tick)
            .max_by_key(|c| c.tick)
            .cloned();
        if let Some(checkpoint) = found {
            self.tick = checkpoint.tick;
            self.working_memory = checkpoint.working_memory;
            self.stm = checkpoint.stm;
            self.mtm = checkpoint.mtm;
            self.failed_approaches = checkpoint.failed_approaches;
            true
        } else {
            false
        }
    }

    pub fn stm_tail(&self, n: usize) -> Vec<StmEntry> {
        let start = self.stm.len().saturating_sub(n);
        self.stm[start..].to_vec()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewTaskEvent {
    pub task_id: Uuid,
    pub kind: String,
    pub tick: u32,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskEvent {
    pub seq_id: i64,
    pub task_id: Uuid,
    pub kind: String,
    pub tick: u32,
    pub payload: Value,
    pub created_at: DateTime<Utc>,
}

#[async_trait]
pub trait HarnessStore: Send + Sync {
    async fn migrate(&self) -> Result<()>;

    async fn create_task(&self, task: &TaskRecord) -> Result<()>;
    async fn put_task(&self, task: &TaskRecord) -> Result<()>;
    async fn get_task(&self, id: Uuid) -> Result<Option<TaskRecord>>;
    async fn list_tasks(&self) -> Result<Vec<TaskRecord>>;

    async fn append_event(&self, event: &NewTaskEvent) -> Result<i64>;
    async fn events(&self, task_id: Uuid) -> Result<Vec<TaskEvent>>;
    async fn events_after(&self, task_id: Uuid, seq: i64) -> Result<Vec<TaskEvent>>;

    async fn put_artifact(&self, artifact: &Artifact) -> Result<()>;
    async fn get_artifact(&self, id: Uuid) -> Result<Option<Artifact>>;
    async fn list_artifacts(&self) -> Result<Vec<Artifact>>;
    async fn search_artifacts(&self, query: &str, limit: usize) -> Result<Vec<Artifact>>;
}

fn state_str(state: A2aTaskState) -> &'static str {
    match state {
        A2aTaskState::Submitted => "submitted",
        A2aTaskState::Working => "working",
        A2aTaskState::InputRequired => "input-required",
        A2aTaskState::Completed => "completed",
        A2aTaskState::Failed => "failed",
        A2aTaskState::Canceled => "canceled",
    }
}

fn state_from_str(value: &str) -> Result<A2aTaskState> {
    match value {
        "submitted" => Ok(A2aTaskState::Submitted),
        "working" => Ok(A2aTaskState::Working),
        "input-required" => Ok(A2aTaskState::InputRequired),
        "completed" => Ok(A2aTaskState::Completed),
        "failed" => Ok(A2aTaskState::Failed),
        "canceled" => Ok(A2aTaskState::Canceled),
        other => Err(HarnessError::Store(format!("unknown task state {other}"))),
    }
}

fn kind_str(kind: ArtifactKind) -> &'static str {
    match kind {
        ArtifactKind::Identity => "identity",
        ArtifactKind::Skill => "skill",
        ArtifactKind::Memory => "memory",
        ArtifactKind::AntiPattern => "anti_pattern",
    }
}

fn kind_from_str(value: &str) -> Result<ArtifactKind> {
    match value {
        "identity" => Ok(ArtifactKind::Identity),
        "skill" => Ok(ArtifactKind::Skill),
        "memory" => Ok(ArtifactKind::Memory),
        "anti_pattern" => Ok(ArtifactKind::AntiPattern),
        other => Err(HarnessError::Store(format!(
            "unknown artifact kind {other}"
        ))),
    }
}

fn text_matches(query: &str, artifact: &Artifact) -> bool {
    let needle = query.to_lowercase();
    needle.is_empty()
        || artifact.name.to_lowercase().contains(&needle)
        || artifact.summary.to_lowercase().contains(&needle)
        || artifact.content.to_lowercase().contains(&needle)
}

#[derive(Default)]
pub struct MemHarnessStore {
    tasks: RwLock<HashMap<Uuid, TaskRecord>>,
    events: RwLock<Vec<TaskEvent>>,
    artifacts: RwLock<HashMap<Uuid, Artifact>>,
    next_seq: AtomicI64,
}

impl MemHarnessStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl HarnessStore for MemHarnessStore {
    async fn migrate(&self) -> Result<()> {
        Ok(())
    }

    async fn create_task(&self, task: &TaskRecord) -> Result<()> {
        self.tasks.write().await.insert(task.id, task.clone());
        Ok(())
    }

    async fn put_task(&self, task: &TaskRecord) -> Result<()> {
        self.tasks.write().await.insert(task.id, task.clone());
        Ok(())
    }

    async fn get_task(&self, id: Uuid) -> Result<Option<TaskRecord>> {
        Ok(self.tasks.read().await.get(&id).cloned())
    }

    async fn list_tasks(&self) -> Result<Vec<TaskRecord>> {
        let mut tasks: Vec<_> = self.tasks.read().await.values().cloned().collect();
        tasks.sort_by_key(|t| t.created_at);
        Ok(tasks)
    }

    async fn append_event(&self, event: &NewTaskEvent) -> Result<i64> {
        let seq_id = self.next_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let stored = TaskEvent {
            seq_id,
            task_id: event.task_id,
            kind: event.kind.clone(),
            tick: event.tick,
            payload: event.payload.clone(),
            created_at: Utc::now(),
        };
        self.events.write().await.push(stored);
        Ok(seq_id)
    }

    async fn events(&self, task_id: Uuid) -> Result<Vec<TaskEvent>> {
        Ok(self
            .events
            .read()
            .await
            .iter()
            .filter(|e| e.task_id == task_id)
            .cloned()
            .collect())
    }

    async fn events_after(&self, task_id: Uuid, seq: i64) -> Result<Vec<TaskEvent>> {
        Ok(self
            .events
            .read()
            .await
            .iter()
            .filter(|e| e.task_id == task_id && e.seq_id > seq)
            .cloned()
            .collect())
    }

    async fn put_artifact(&self, artifact: &Artifact) -> Result<()> {
        self.artifacts
            .write()
            .await
            .insert(artifact.id, artifact.clone());
        Ok(())
    }

    async fn get_artifact(&self, id: Uuid) -> Result<Option<Artifact>> {
        Ok(self.artifacts.read().await.get(&id).cloned())
    }

    async fn list_artifacts(&self) -> Result<Vec<Artifact>> {
        let mut artifacts: Vec<_> = self.artifacts.read().await.values().cloned().collect();
        artifacts.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(artifacts)
    }

    async fn search_artifacts(&self, query: &str, limit: usize) -> Result<Vec<Artifact>> {
        let artifacts = self.artifacts.read().await;
        let mut hits: Vec<_> = artifacts
            .values()
            .filter(|a| text_matches(query, a))
            .cloned()
            .collect();
        hits.sort_by(|a, b| a.name.cmp(&b.name));
        hits.truncate(limit);
        Ok(hits)
    }
}

pub struct PgHarnessStore {
    pool: sqlx::postgres::PgPool,
}

impl PgHarnessStore {
    pub async fn connect(url: &str) -> Result<Self> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(5)
            .connect(url)
            .await?;
        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }

    pub fn pool(&self) -> &sqlx::postgres::PgPool {
        &self.pool
    }
}

fn task_from_row(row: &sqlx::postgres::PgRow) -> Result<TaskRecord> {
    use sqlx::Row;
    let state: String = row.try_get("state")?;
    let target: Value = row.try_get("target")?;
    Ok(TaskRecord {
        id: row.try_get("id")?,
        goal: row.try_get("goal")?,
        eval_criteria: row.try_get("eval_criteria")?,
        state: state_from_str(&state)?,
        tick: row.try_get::<i32, _>("tick")? as u32,
        max_ticks: row.try_get::<i32, _>("max_ticks")? as u32,
        parent: row.try_get("parent")?,
        target: serde_json::from_value(target)?,
        required_servers: serde_json::from_value(row.try_get("required_servers")?)?,
        working_memory: row.try_get("working_memory")?,
        stm: serde_json::from_value(row.try_get("stm")?)?,
        mtm: serde_json::from_value(row.try_get("mtm")?)?,
        failed_approaches: serde_json::from_value(row.try_get("failed_approaches")?)?,
        checkpoints: serde_json::from_value(row.try_get("checkpoints")?)?,
        artifacts: serde_json::from_value(row.try_get("artifacts")?)?,
        metadata: row.try_get("metadata")?,
        error: row.try_get("error")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn artifact_from_row(row: &sqlx::postgres::PgRow) -> Result<Artifact> {
    use sqlx::Row;
    let kind: String = row.try_get("kind")?;
    Ok(Artifact {
        id: row.try_get("id")?,
        kind: kind_from_str(&kind)?,
        name: row.try_get("name")?,
        summary: row.try_get("summary")?,
        content: row.try_get("content")?,
        xp: row.try_get::<f32, _>("xp")?,
        level: row.try_get::<i32, _>("level")? as u32,
    })
}

fn event_from_row(row: &sqlx::postgres::PgRow) -> Result<TaskEvent> {
    use sqlx::Row;
    Ok(TaskEvent {
        seq_id: row.try_get("seq_id")?,
        task_id: row.try_get("task_id")?,
        kind: row.try_get("kind")?,
        tick: row.try_get::<i32, _>("tick")? as u32,
        payload: row.try_get("payload")?,
        created_at: row.try_get("created_at")?,
    })
}

#[async_trait]
impl HarnessStore for PgHarnessStore {
    async fn migrate(&self) -> Result<()> {
        let statements = [
            r#"CREATE TABLE IF NOT EXISTS tasks (
                id UUID PRIMARY KEY,
                goal TEXT NOT NULL,
                eval_criteria TEXT NOT NULL,
                state TEXT NOT NULL,
                tick INT NOT NULL DEFAULT 0,
                max_ticks INT NOT NULL DEFAULT 8,
                parent UUID,
                target JSONB NOT NULL DEFAULT '{"type":"local_ctm"}'::jsonb,
                required_servers JSONB NOT NULL DEFAULT '[]'::jsonb,
                working_memory JSONB NOT NULL DEFAULT '{}'::jsonb,
                stm JSONB NOT NULL DEFAULT '[]'::jsonb,
                mtm JSONB NOT NULL DEFAULT '[]'::jsonb,
                failed_approaches JSONB NOT NULL DEFAULT '[]'::jsonb,
                checkpoints JSONB NOT NULL DEFAULT '[]'::jsonb,
                artifacts JSONB NOT NULL DEFAULT '[]'::jsonb,
                metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
                error TEXT,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            )"#,
            r#"CREATE TABLE IF NOT EXISTS artifacts (
                id UUID PRIMARY KEY,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                summary TEXT NOT NULL,
                content TEXT NOT NULL,
                xp REAL NOT NULL DEFAULT 0,
                level INT NOT NULL DEFAULT 0,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            )"#,
            r#"CREATE TABLE IF NOT EXISTS task_events (
                seq_id BIGSERIAL PRIMARY KEY,
                task_id UUID NOT NULL,
                kind TEXT NOT NULL,
                tick INT NOT NULL DEFAULT 0,
                payload JSONB NOT NULL DEFAULT '{}'::jsonb,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            )"#,
            "CREATE INDEX IF NOT EXISTS task_events_task_id_seq_idx ON task_events (task_id, seq_id)",
            "CREATE INDEX IF NOT EXISTS artifacts_name_idx ON artifacts (name)",
            r#"CREATE OR REPLACE FUNCTION task_events_notify() RETURNS trigger AS $$
                BEGIN
                    PERFORM pg_notify('task_events_chan', NEW.task_id::text);
                    RETURN NEW;
                END;
                $$ LANGUAGE plpgsql"#,
            "DROP TRIGGER IF EXISTS task_events_notify_trg ON task_events",
            r#"CREATE TRIGGER task_events_notify_trg AFTER INSERT ON task_events
                FOR EACH ROW EXECUTE FUNCTION task_events_notify()"#,
        ];
        for statement in statements {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        // pgvector is optional; a failure here records the degraded FTS mode.
        let vector = sqlx::query("CREATE EXTENSION IF NOT EXISTS vector")
            .execute(&self.pool)
            .await;
        if vector.is_ok() {
            let _ = sqlx::query(
                "ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS embedding vector(1536)",
            )
            .execute(&self.pool)
            .await;
        }
        Ok(())
    }

    async fn create_task(&self, task: &TaskRecord) -> Result<()> {
        self.put_task(task).await
    }

    async fn put_task(&self, task: &TaskRecord) -> Result<()> {
        sqlx::query(
            r#"INSERT INTO tasks (id, goal, eval_criteria, state, tick, max_ticks, parent, target,
                required_servers, working_memory, stm, mtm, failed_approaches, checkpoints,
                artifacts, metadata, error, created_at, updated_at)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19)
            ON CONFLICT (id) DO UPDATE SET
                goal = EXCLUDED.goal,
                eval_criteria = EXCLUDED.eval_criteria,
                state = EXCLUDED.state,
                tick = EXCLUDED.tick,
                max_ticks = EXCLUDED.max_ticks,
                parent = EXCLUDED.parent,
                target = EXCLUDED.target,
                required_servers = EXCLUDED.required_servers,
                working_memory = EXCLUDED.working_memory,
                stm = EXCLUDED.stm,
                mtm = EXCLUDED.mtm,
                failed_approaches = EXCLUDED.failed_approaches,
                checkpoints = EXCLUDED.checkpoints,
                artifacts = EXCLUDED.artifacts,
                metadata = EXCLUDED.metadata,
                error = EXCLUDED.error,
                updated_at = EXCLUDED.updated_at"#,
        )
        .bind(task.id)
        .bind(&task.goal)
        .bind(&task.eval_criteria)
        .bind(state_str(task.state))
        .bind(task.tick as i32)
        .bind(task.max_ticks as i32)
        .bind(task.parent)
        .bind(serde_json::to_value(&task.target)?)
        .bind(serde_json::to_value(&task.required_servers)?)
        .bind(&task.working_memory)
        .bind(serde_json::to_value(&task.stm)?)
        .bind(serde_json::to_value(&task.mtm)?)
        .bind(serde_json::to_value(&task.failed_approaches)?)
        .bind(serde_json::to_value(&task.checkpoints)?)
        .bind(serde_json::to_value(&task.artifacts)?)
        .bind(&task.metadata)
        .bind(&task.error)
        .bind(task.created_at)
        .bind(task.updated_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_task(&self, id: Uuid) -> Result<Option<TaskRecord>> {
        let row = sqlx::query(
            "SELECT id, goal, eval_criteria, state, tick, max_ticks, parent, target, \
             required_servers, working_memory, stm, mtm, failed_approaches, checkpoints, \
             artifacts, metadata, error, created_at, updated_at FROM tasks WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(task_from_row).transpose()
    }

    async fn list_tasks(&self) -> Result<Vec<TaskRecord>> {
        let rows = sqlx::query(
            "SELECT id, goal, eval_criteria, state, tick, max_ticks, parent, target, \
             required_servers, working_memory, stm, mtm, failed_approaches, checkpoints, \
             artifacts, metadata, error, created_at, updated_at FROM tasks ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(task_from_row).collect()
    }

    async fn append_event(&self, event: &NewTaskEvent) -> Result<i64> {
        let row: (i64,) = sqlx::query_as(
            "INSERT INTO task_events (task_id, kind, tick, payload) VALUES ($1,$2,$3,$4) \
             RETURNING seq_id",
        )
        .bind(event.task_id)
        .bind(&event.kind)
        .bind(event.tick as i32)
        .bind(&event.payload)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.0)
    }

    async fn events(&self, task_id: Uuid) -> Result<Vec<TaskEvent>> {
        let rows = sqlx::query(
            "SELECT seq_id, task_id, kind, tick, payload, created_at FROM task_events \
             WHERE task_id = $1 ORDER BY seq_id",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(event_from_row).collect()
    }

    async fn events_after(&self, task_id: Uuid, seq: i64) -> Result<Vec<TaskEvent>> {
        let rows = sqlx::query(
            "SELECT seq_id, task_id, kind, tick, payload, created_at FROM task_events \
             WHERE task_id = $1 AND seq_id > $2 ORDER BY seq_id",
        )
        .bind(task_id)
        .bind(seq)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(event_from_row).collect()
    }

    async fn put_artifact(&self, artifact: &Artifact) -> Result<()> {
        sqlx::query(
            r#"INSERT INTO artifacts (id, kind, name, summary, content, xp, level)
            VALUES ($1,$2,$3,$4,$5,$6,$7)
            ON CONFLICT (id) DO UPDATE SET
                kind = EXCLUDED.kind,
                name = EXCLUDED.name,
                summary = EXCLUDED.summary,
                content = EXCLUDED.content,
                xp = EXCLUDED.xp,
                level = EXCLUDED.level,
                updated_at = NOW()"#,
        )
        .bind(artifact.id)
        .bind(kind_str(artifact.kind))
        .bind(&artifact.name)
        .bind(&artifact.summary)
        .bind(&artifact.content)
        .bind(artifact.xp)
        .bind(artifact.level as i32)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_artifact(&self, id: Uuid) -> Result<Option<Artifact>> {
        let row = sqlx::query(
            "SELECT id, kind, name, summary, content, xp, level FROM artifacts WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(artifact_from_row).transpose()
    }

    async fn list_artifacts(&self) -> Result<Vec<Artifact>> {
        let rows = sqlx::query(
            "SELECT id, kind, name, summary, content, xp, level FROM artifacts ORDER BY name",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(artifact_from_row).collect()
    }

    async fn search_artifacts(&self, query: &str, limit: usize) -> Result<Vec<Artifact>> {
        let rows = sqlx::query(
            r#"SELECT id, kind, name, summary, content, xp, level FROM artifacts
            WHERE to_tsvector('english', name || ' ' || summary || ' ' || content)
                  @@ plainto_tsquery('english', $1)
            ORDER BY name
            LIMIT $2"#,
        )
        .bind(query)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(artifact_from_row).collect()
    }
}
