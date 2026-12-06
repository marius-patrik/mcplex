use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::cancel::CancelToken;
use crate::ctm::{Ctm, SpawnRequest};
use crate::error::{HarnessError, Result};
use crate::models::{A2aTaskState, AgentTarget, Artifact};
use crate::store::{HarnessStore, TaskEvent, TaskRecord};

#[derive(Clone)]
pub struct A2aState {
    pub ctm: Arc<Ctm>,
    pub port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCard {
    pub name: String,
    pub description: String,
    pub url: String,
    pub version: String,
    pub capabilities: AgentCapabilities,
    pub skills: Vec<AgentSkill>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCapabilities {
    pub streaming: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSkill {
    pub id: String,
    pub name: String,
}

pub fn agent_card(port: u16) -> AgentCard {
    AgentCard {
        name: "mcplex-harness".to_string(),
        description: "Fractal CTM + A2A agent harness".to_string(),
        url: format!("http://127.0.0.1:{port}"),
        version: "0.1.0".to_string(),
        capabilities: AgentCapabilities { streaming: true },
        skills: vec![AgentSkill {
            id: "ctm".to_string(),
            name: "CTM task execution".to_string(),
        }],
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusView {
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskView {
    pub id: Uuid,
    pub status: StatusView,
    pub artifacts: Vec<Artifact>,
    pub metadata: Value,
    pub tick: u32,
}

pub fn state_name(state: A2aTaskState) -> &'static str {
    match state {
        A2aTaskState::Submitted => "submitted",
        A2aTaskState::Working => "working",
        A2aTaskState::InputRequired => "input-required",
        A2aTaskState::Completed => "completed",
        A2aTaskState::Failed => "failed",
        A2aTaskState::Canceled => "canceled",
    }
}

pub async fn task_view(store: &dyn HarnessStore, task: &TaskRecord) -> Result<TaskView> {
    let mut artifacts = Vec::new();
    for id in &task.artifacts {
        if let Some(artifact) = store.get_artifact(*id).await? {
            artifacts.push(artifact);
        }
    }
    let mut metadata = task.metadata.clone();
    if let Value::Object(map) = &mut metadata {
        map.insert("goal".to_string(), Value::String(task.goal.clone()));
        map.insert(
            "eval_criteria".to_string(),
            Value::String(task.eval_criteria.clone()),
        );
        map.insert(
            "parent".to_string(),
            task.parent
                .map(|id| Value::String(id.to_string()))
                .unwrap_or(Value::Null),
        );
    }
    Ok(TaskView {
        id: task.id,
        status: StatusView {
            state: state_name(task.state).to_string(),
        },
        artifacts,
        metadata,
        tick: task.tick,
    })
}

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }
}

impl From<HarnessError> for ApiError {
    fn from(error: HarnessError) -> Self {
        let status = match error {
            HarnessError::NotFound(_) => StatusCode::NOT_FOUND,
            HarnessError::Invalid(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self {
            status,
            message: error.to_string(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({"error": self.message}))).into_response()
    }
}

pub fn router(ctm: Arc<Ctm>, port: u16) -> Router {
    let state = A2aState { ctm, port };
    Router::new()
        .route("/.well-known/agent-card.json", get(get_agent_card))
        .route("/tasks/send", post(send_task))
        .route("/tasks/{id}", get(get_task))
        .route("/tasks/{id}/cancel", post(cancel_task))
        .route("/tasks/{id}/subscribe", get(subscribe))
        .route("/rpc", post(rpc))
        .with_state(state)
}

pub async fn serve(ctm: Arc<Ctm>, addr: std::net::SocketAddr) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let port = listener.local_addr()?.port();
    axum::serve(listener, router(ctm, port))
        .await
        .map_err(|error| HarnessError::Http(error.to_string()))
}

async fn get_agent_card(State(state): State<A2aState>) -> Json<AgentCard> {
    Json(agent_card(state.port))
}

fn parse_spawn(body: &Value) -> Result<SpawnRequest> {
    let metadata = body.get("metadata").cloned().unwrap_or(Value::Null);
    let message_text = body
        .pointer("/message/parts")
        .and_then(|parts| parts.as_array())
        .and_then(|parts| parts.iter().find_map(|p| p.get("text")?.as_str()))
        .map(str::to_string);

    let goal = body
        .get("goal")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            metadata
                .get("goal")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or(message_text)
        .ok_or_else(|| HarnessError::Invalid("goal is required".to_string()))?;

    let eval_criteria = body
        .get("eval_criteria")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            metadata
                .get("eval_criteria")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "task completed".to_string());

    let parent = metadata
        .get("parent")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok());

    let target = metadata
        .get("target")
        .and_then(|value| serde_json::from_value::<AgentTarget>(value.clone()).ok());

    let required_servers = body
        .get("required_servers")
        .or_else(|| metadata.get("required_servers"))
        .and_then(|value| serde_json::from_value::<Vec<String>>(value.clone()).ok())
        .unwrap_or_default();

    let max_ticks = body
        .get("max_ticks")
        .or_else(|| metadata.get("max_ticks"))
        .and_then(Value::as_u64)
        .map(|v| v as u32);

    Ok(SpawnRequest {
        goal,
        eval_criteria,
        target,
        required_servers,
        max_ticks,
        parent,
        metadata,
    })
}

async fn send_task(
    State(state): State<A2aState>,
    Json(body): Json<Value>,
) -> std::result::Result<Json<TaskView>, ApiError> {
    let request = parse_spawn(&body)?;
    let id = state.ctm.spawn(request).await?;
    let task = state
        .ctm
        .store
        .get_task(id)
        .await?
        .ok_or_else(|| ApiError::not_found("task disappeared"))?;
    let view = task_view(state.ctm.store.as_ref(), &task).await?;
    Ok(Json(view))
}

async fn get_task(
    State(state): State<A2aState>,
    Path(id): Path<String>,
) -> std::result::Result<Json<TaskView>, ApiError> {
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::bad_request("invalid task id"))?;
    let task = state
        .ctm
        .store
        .get_task(id)
        .await?
        .ok_or_else(|| ApiError::not_found("task not found"))?;
    let view = task_view(state.ctm.store.as_ref(), &task).await?;
    Ok(Json(view))
}

async fn cancel_task(
    State(state): State<A2aState>,
    Path(id): Path<String>,
) -> std::result::Result<Json<TaskView>, ApiError> {
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::bad_request("invalid task id"))?;
    state.ctm.cancel(id).await?;
    let task = state
        .ctm
        .store
        .get_task(id)
        .await?
        .ok_or_else(|| ApiError::not_found("task not found"))?;
    let view = task_view(state.ctm.store.as_ref(), &task).await?;
    Ok(Json(view))
}

fn sse_name(kind: &str) -> &'static str {
    match kind {
        "task" => "task",
        "status" | "completed" | "failed" => "status",
        "artifact" => "artifact",
        _ => "delta",
    }
}

fn event_name(event: &TaskEvent) -> &'static str {
    sse_name(&event.kind)
}

fn terminal_state(kind: &str, payload: &Value) -> bool {
    if matches!(kind, "completed" | "failed") {
        return true;
    }
    kind == "status"
        && payload
            .get("state")
            .and_then(Value::as_str)
            .is_some_and(|s| matches!(s, "completed" | "failed" | "canceled"))
}

async fn subscribe(
    State(state): State<A2aState>,
    Path(id): Path<String>,
) -> std::result::Result<Response, ApiError> {
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::bad_request("invalid task id"))?;
    let task = state
        .ctm
        .store
        .get_task(id)
        .await?
        .ok_or_else(|| ApiError::not_found("task not found"))?;
    let store = state.ctm.store.clone();
    let mut rx = state.ctm.hub.subscribe();

    let stream = async_stream::stream! {
        let view = match task_view(store.as_ref(), &task).await {
            Ok(view) => view,
            Err(error) => {
                yield Ok::<Event, Infallible>(
                    Event::default().event("status").data(json!({"error": error.to_string()}).to_string()),
                );
                return;
            }
        };
        yield Ok::<Event, Infallible>(
            Event::default().event("task").data(json!(view).to_string()),
        );
        for artifact in &view.artifacts {
            yield Ok(Event::default().event("artifact").data(json!(artifact).to_string()));
        }

        let replayed = store.events(id).await.unwrap_or_default();
        let mut terminal = state_name(task.state) != "working" && state_name(task.state) != "submitted";
        for event in replayed {
            let name = event_name(&event);
            if terminal_state(&event.kind, &event.payload) {
                terminal = true;
            }
            yield Ok(Event::default().event(name).data(json!(event).to_string()));
        }
        if terminal {
            yield Ok(Event::default().event("status").data(json!({
                "task_id": id,
                "state": state_name(task.state),
                "tick": task.tick,
            }).to_string()));
            return;
        }

        loop {
            match rx.recv().await {
                Ok(event) if event.task_id == id => {
                    let name = event_name(&event);
                    let is_terminal = terminal_state(&event.kind, &event.payload);
                    yield Ok(Event::default().event(name).data(json!(event).to_string()));
                    if is_terminal {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    };

    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response())
}

async fn rpc(State(state): State<A2aState>, Json(body): Json<Value>) -> Response {
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = body.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "tasks/send" => match parse_spawn(&params) {
            Ok(request) => match state.ctm.spawn(request).await {
                Ok(task_id) => match state.ctm.store.get_task(task_id).await {
                    Ok(Some(task)) => task_view(state.ctm.store.as_ref(), &task)
                        .await
                        .map(|view| json!(view)),
                    Ok(None) => Err(HarnessError::NotFound("task".to_string())),
                    Err(error) => Err(error),
                },
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        },
        "tasks/get" => match parse_uuid_param(&params, "id") {
            Ok(task_id) => match state.ctm.store.get_task(task_id).await {
                Ok(Some(task)) => task_view(state.ctm.store.as_ref(), &task)
                    .await
                    .map(|view| json!(view)),
                Ok(None) => Err(HarnessError::NotFound("task".to_string())),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        },
        "tasks/cancel" => match parse_uuid_param(&params, "id") {
            Ok(task_id) => match state.ctm.cancel(task_id).await {
                Ok(_) => match state.ctm.store.get_task(task_id).await {
                    Ok(Some(task)) => task_view(state.ctm.store.as_ref(), &task)
                        .await
                        .map(|view| json!(view)),
                    Ok(None) => Err(HarnessError::NotFound("task".to_string())),
                    Err(error) => Err(error),
                },
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        },
        "tasks/sendSubscribe" => Err(HarnessError::Invalid(
            "use GET /tasks/{id}/subscribe for SSE".to_string(),
        )),
        other => Err(HarnessError::Invalid(format!("unknown method {other}"))),
    };

    match result {
        Ok(value) => Json(json!({"jsonrpc": "2.0", "id": id, "result": value})).into_response(),
        Err(error) => {
            let code = match error {
                HarnessError::NotFound(_) => -32001,
                HarnessError::Invalid(_) => -32602,
                _ => -32603,
            };
            Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": code, "message": error.to_string()},
            }))
            .into_response()
        }
    }
}

fn parse_uuid_param(params: &Value, field: &str) -> Result<Uuid> {
    params
        .get(field)
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| HarnessError::Invalid(format!("{field} must be a uuid")))
}

fn base_url(card_url: &str) -> String {
    card_url
        .trim_end_matches('/')
        .strip_suffix("/.well-known/agent-card.json")
        .unwrap_or_else(|| card_url.trim_end_matches('/'))
        .to_string()
}

/// Delegates one subtask to a remote A2A peer and polls until terminal.
pub async fn delegate_remote(
    card_url: &str,
    goal: &str,
    eval_criteria: &str,
    token: &CancelToken,
) -> Result<Value> {
    let client = reqwest::Client::new();
    let mut base = base_url(card_url);

    // Discover the advertised endpoint from the AgentCard when it is available.
    if let Ok(response) = client.get(card_url).send().await
        && response.status().is_success()
        && let Ok(card) = response.json::<Value>().await
        && let Some(url) = card.get("url").and_then(Value::as_str)
    {
        base = url.trim_end_matches('/').to_string();
    }

    let body = json!({
        "message": {"role": "user", "parts": [{"type": "text", "text": goal}]},
        "metadata": {"goal": goal, "eval_criteria": eval_criteria},
    });
    let response = client
        .post(format!("{base}/tasks/send"))
        .json(&body)
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(HarnessError::Http(format!(
            "remote tasks/send returned {}",
            response.status()
        )));
    }
    let view: Value = response.json().await?;
    let id = view
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| HarnessError::Http("remote task had no id".to_string()))?
        .to_string();

    if let Ok(response) = client
        .get(format!("{base}/tasks/{id}/subscribe"))
        .send()
        .await
        && response.status().is_success()
    {
        let mut stream = response.bytes_stream();
        let mut buffer = String::new();
        let mut terminal = false;
        while let Some(chunk) = stream.next().await {
            if token.is_cancelled() {
                let _ = client
                    .post(format!("{base}/tasks/{id}/cancel"))
                    .send()
                    .await;
                return Err(HarnessError::Tool("remote task cancelled".to_string()));
            }
            let Ok(chunk) = chunk else { break };
            buffer.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(position) = buffer.find('\n') {
                let line = buffer[..position].trim_end_matches('\r').to_string();
                buffer.drain(..=position);
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let Ok(value) = serde_json::from_str::<Value>(data.trim()) else {
                    continue;
                };
                if let Some(state) = value
                    .pointer("/status/state")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("state").and_then(Value::as_str))
                    && matches!(state, "completed" | "failed" | "canceled")
                {
                    terminal = true;
                }
                if matches!(
                    value.get("kind").and_then(Value::as_str),
                    Some("completed" | "failed")
                ) {
                    terminal = true;
                }
            }
            if terminal {
                break;
            }
        }
        if terminal {
            let current: Value = client
                .get(format!("{base}/tasks/{id}"))
                .send()
                .await?
                .json()
                .await?;
            let state = current
                .pointer("/status/state")
                .and_then(Value::as_str)
                .unwrap_or("working");
            return match state {
                "completed" => Ok(current),
                other => Err(HarnessError::Tool(format!("remote task {other}"))),
            };
        }
    }

    for _ in 0..300 {
        if token.is_cancelled() {
            let _ = client
                .post(format!("{base}/tasks/{id}/cancel"))
                .send()
                .await;
            return Err(HarnessError::Tool("remote task cancelled".to_string()));
        }
        let response = client.get(format!("{base}/tasks/{id}")).send().await?;
        if response.status().is_success() {
            let current: Value = response.json().await?;
            let state = current
                .pointer("/status/state")
                .and_then(Value::as_str)
                .unwrap_or("working");
            match state {
                "completed" => return Ok(current),
                "failed" | "canceled" => {
                    return Err(HarnessError::Tool(format!("remote task {state}")));
                }
                _ => {}
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            _ = token.cancelled() => {
                return Err(HarnessError::Tool("remote task cancelled".to_string()));
            }
        }
    }
    Err(HarnessError::Tool("remote task timed out".to_string()))
}
