use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use uuid::Uuid;

use crate::ctm::{Ctm, SpawnRequest};
use crate::error::Result;
use crate::models::A2aTaskState;
use crate::store::TaskEvent;

#[derive(Debug, Clone, Default)]
struct Session {
    cwd: String,
    last_task: Option<Uuid>,
}

fn session_update(event: &TaskEvent) -> Option<Value> {
    match event.kind.as_str() {
        "thought" => Some(json!({
            "type": "thought",
            "tick": event.tick,
            "text": event.payload.get("intent").cloned().unwrap_or(Value::Null).to_string(),
        })),
        "tool_call" => Some(json!({
            "type": "tool_call",
            "id": event.seq_id.to_string(),
            "name": event.payload.get("objective").and_then(Value::as_str).unwrap_or("ptc"),
            "args": event.payload,
            "status": if event.payload.get("error").is_some_and(|v| !v.is_null()) { "error" } else { "ok" },
        })),
        "subtask_spawned" => Some(json!({
            "type": "plan",
            "nodes": [{
                "id": event.payload.get("temp_id").cloned().unwrap_or(Value::Null),
                "goal": event.payload.get("goal").cloned().unwrap_or(Value::Null),
                "depends_on": [],
            }],
        })),
        "diff" => Some(json!({
            "type": "diff",
            "uri": format!("task://{}", event.task_id),
            "patch": event.payload.get("patch").cloned().unwrap_or(Value::Null),
        })),
        "completed" => Some(json!({
            "type": "completed",
            "summary": event.payload.get("summary").cloned().unwrap_or(Value::Null),
        })),
        "failed" => Some(json!({
            "type": "failed",
            "error": event.payload.get("error").cloned().unwrap_or(Value::Null),
        })),
        _ => None,
    }
}

fn terminal(state: A2aTaskState) -> bool {
    matches!(
        state,
        A2aTaskState::Completed | A2aTaskState::Failed | A2aTaskState::Canceled
    )
}

fn stop_reason(state: A2aTaskState) -> &'static str {
    match state {
        A2aTaskState::Completed => "end_turn",
        A2aTaskState::Canceled => "cancelled",
        A2aTaskState::Failed => "error",
        _ => "end_turn",
    }
}

async fn write_message<W>(writer: &mut W, message: &Value) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    let mut bytes = serde_json::to_vec(message)?;
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

async fn notify<W>(writer: &mut W, session_id: &str, update: Value) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    write_message(
        writer,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": session_id, "update": update},
        }),
    )
    .await
}

async fn run_prompt<W>(
    ctm: &Arc<Ctm>,
    writer: &mut W,
    session_id: &str,
    params: &Value,
    sessions: &mut HashMap<String, Session>,
) -> Result<Value>
where
    W: AsyncWrite + Unpin,
{
    let goal = params
        .get("prompt")
        .and_then(|prompt| prompt.as_array())
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|text| !text.is_empty())
        .or_else(|| {
            params
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "Complete the requested task".to_string());

    let eval_criteria = params
        .get("eval_criteria")
        .and_then(Value::as_str)
        .unwrap_or("task completed");
    let max_ticks = params
        .get("max_ticks")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let cwd = sessions
        .get(session_id)
        .map(|session| session.cwd.clone())
        .unwrap_or_default();
    let metadata = json!({"source": "acp", "session": session_id, "cwd": cwd});

    let id = ctm
        .spawn(SpawnRequest {
            goal,
            eval_criteria: eval_criteria.to_string(),
            target: None,
            required_servers: Vec::new(),
            max_ticks,
            parent: None,
            metadata,
        })
        .await?;

    if let Some(session) = sessions.get_mut(session_id) {
        session.last_task = Some(id);
    }

    let mut last_seq = 0i64;
    let final_state = loop {
        let events = ctm.store.events_after(id, last_seq).await?;
        for event in events {
            last_seq = event.seq_id;
            if let Some(update) = session_update(&event) {
                notify(writer, session_id, update).await?;
            }
        }
        if let Some(task) = ctm.store.get_task(id).await?
            && terminal(task.state)
        {
            break task.state;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    Ok(json!({"stopReason": stop_reason(final_state)}))
}

pub async fn serve_stdio(ctm: Arc<Ctm>) -> Result<()> {
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin).lines();
    let mut writer = tokio::io::stdout();
    let mut sessions: HashMap<String, Session> = HashMap::new();

    while let Some(line) = reader.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                write_message(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": {"code": -32700, "message": error.to_string()},
                    }),
                )
                .await?;
                continue;
            }
        };

        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        let response = match method.as_str() {
            "initialize" => Ok(json!({
                "protocolVersion": "0.1.0",
                "agentInfo": {
                    "name": "mcp-harness",
                    "version": env!("CARGO_PKG_VERSION"),
                },
            })),
            "session/new" => {
                let session_id = Uuid::new_v4().to_string();
                let cwd = params
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                sessions.insert(
                    session_id.clone(),
                    Session {
                        cwd,
                        last_task: None,
                    },
                );
                Ok(json!({"sessionId": session_id}))
            }
            "session/prompt" => {
                let session_id = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if !sessions.contains_key(&session_id) {
                    Err((-32602, "unknown session".to_string()))
                } else {
                    run_prompt(&ctm, &mut writer, &session_id, &params, &mut sessions)
                        .await
                        .map_err(|error| (-32603, error.to_string()))
                }
            }
            "session/cancel" => {
                let session_id = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let task = sessions.get(&session_id).and_then(|s| s.last_task);
                match task {
                    Some(task_id) => ctm
                        .cancel(task_id)
                        .await
                        .map(|_| json!({"cancelled": true}))
                        .map_err(|error| (-32603, error.to_string())),
                    None => Ok(json!({"cancelled": false})),
                }
            }
            other => Err((-32601, format!("method not found: {other}"))),
        };

        let envelope = match response {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": code, "message": message},
            }),
        };
        write_message(&mut writer, &envelope).await?;
    }
    Ok(())
}
