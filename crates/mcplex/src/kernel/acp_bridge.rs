//! ACP client bridge between the Rune shell and `mcp-harness`.
//!
//! The harness speaks line-delimited JSON-RPC 2.0 over stdio (`mcp-harness acp`).
//! Requests are matched by numeric id; `session/update` notifications are fanned
//! out on a broadcast channel so the shell (and tests) can render progress while
//! `session/prompt` is still in flight.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};

/// The JSON-RPC version and protocol version this bridge speaks.
pub const ACP_PROTOCOL_VERSION: &str = "0.1.0";

#[derive(Debug, Error)]
pub enum AcpError {
    #[error("failed to spawn the ACP harness: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("ACP stdio error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ACP JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("ACP error {code}: {message}")]
    Rpc { code: i64, message: String },
    #[error("ACP bridge is closed")]
    Closed,
}

pub type Result<T> = std::result::Result<T, AcpError>;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

/// A live ACP client session with one `mcp-harness` child process.
pub struct AcpBridge {
    child: Mutex<Child>,
    writer: mpsc::UnboundedSender<Value>,
    pending: Pending,
    next_id: AtomicU64,
    updates: broadcast::Sender<Value>,
}

impl AcpBridge {
    /// Spawn `<bin> <args...>` and wire its stdio to the bridge.
    pub async fn spawn(bin: impl AsRef<OsStr>, args: &[&str]) -> Result<Self> {
        Self::spawn_with_env(bin, args, &[]).await
    }

    /// Spawn with explicit child environment variables (used by e2e scripts to
    /// select a deterministic mock LLM without mutating the test process env).
    pub async fn spawn_with_env(
        bin: impl AsRef<OsStr>,
        args: &[&str],
        envs: &[(&str, &str)],
    ) -> Result<Self> {
        let mut command = Command::new(bin);
        command
            .args(args)
            .envs(envs.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        let child = command.spawn().map_err(AcpError::Spawn)?;
        Self::from_child(child)
    }

    fn from_child(mut child: Child) -> Result<Self> {
        let Some(stdin) = child.stdin.take() else {
            return Err(AcpError::Closed);
        };
        let Some(stdout) = child.stdout.take() else {
            return Err(AcpError::Closed);
        };

        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let (writer, mut writer_rx) = mpsc::unbounded_channel::<Value>();
        let (updates, _) = broadcast::channel(256);

        // Single writer task: serializes every outgoing frame, including the
        // permission replies produced by the reader task.
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(message) = writer_rx.recv().await {
                let mut bytes = match serde_json::to_vec(&message) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        tracing::warn!(?error, "dropping unencodable ACP message");
                        continue;
                    }
                };
                bytes.push(b'\n');
                if stdin.write_all(&bytes).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });

        let pending_for_reader = Arc::clone(&pending);
        let updates_for_reader = updates.clone();
        let writer_for_reader = writer.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            loop {
                let line = match lines.next_line().await {
                    Ok(Some(line)) => line,
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(%error, "ACP stdout read failed");
                        break;
                    }
                };
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let message: Value = match serde_json::from_str(line) {
                    Ok(message) => message,
                    Err(error) => {
                        tracing::warn!(%error, "ignoring malformed ACP line");
                        continue;
                    }
                };

                let method = message.get("method").and_then(Value::as_str);
                let id = message.get("id").cloned();

                if method.is_none() {
                    // Response to one of our requests.
                    if let Some(id) = id.as_ref().and_then(Value::as_u64) {
                        let result = match message.get("error") {
                            Some(error) => Err(AcpError::Rpc {
                                code: error.get("code").and_then(Value::as_i64).unwrap_or(-32603),
                                message: error
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("unknown ACP error")
                                    .to_string(),
                            }),
                            None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                        };
                        if let Some(tx) = pending_for_reader.lock().await.remove(&id) {
                            let _ = tx.send(result);
                        }
                    }
                    continue;
                }

                match method {
                    Some("session/update") => {
                        let params = message.get("params").cloned().unwrap_or(Value::Null);
                        let update = params.get("update").cloned().unwrap_or(params);
                        let _ = updates_for_reader.send(update);
                    }
                    Some("session/request_permission") => {
                        // The shell approval gate owns the policy; the default
                        // adapter approves the first offered option and the
                        // gate can later decide via its own policy engine.
                        let option = message
                            .pointer("/params/options/0/optionId")
                            .and_then(Value::as_str)
                            .unwrap_or("allow")
                            .to_string();
                        let _ = writer_for_reader.send(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"optionId": option},
                        }));
                    }
                    Some(other) => {
                        if let Some(id) = id {
                            let _ = writer_for_reader.send(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": {"code": -32601, "message": format!("method not found: {other}")},
                            }));
                        }
                    }
                    None => {}
                }
            }

            // Transport closed: unblock every pending request.
            let mut pending = pending_for_reader.lock().await;
            for (_, tx) in pending.drain() {
                let _ = tx.send(Err(AcpError::Closed));
            }
        });

        Ok(Self {
            child: Mutex::new(child),
            writer,
            pending,
            next_id: AtomicU64::new(0),
            updates,
        })
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        self.writer
            .send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .map_err(|_| AcpError::Closed)?;
        match rx.await {
            Ok(result) => result,
            Err(_) => Err(AcpError::Closed),
        }
    }

    /// `initialize` -> `{protocolVersion, agentInfo}`.
    pub async fn initialize(&self) -> Result<Value> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": ACP_PROTOCOL_VERSION,
                "clientInfo": {"name": "mcplex", "version": env!("CARGO_PKG_VERSION")},
            }),
        )
        .await
    }

    /// `session/new` -> `{sessionId}`.
    pub async fn new_session(&self, cwd: &str, mcp_servers: Value) -> Result<String> {
        let result = self
            .request(
                "session/new",
                json!({"cwd": cwd, "mcpServers": mcp_servers}),
            )
            .await?;
        result
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| AcpError::Rpc {
                code: -32603,
                message: "session/new returned no sessionId".to_string(),
            })
    }

    /// `session/prompt` -> `{stopReason}`. Progress arrives through [`updates`].
    pub async fn prompt(
        &self,
        session_id: &str,
        text: &str,
        eval_criteria: &str,
        max_ticks: Option<u32>,
    ) -> Result<Value> {
        let mut params = json!({
            "sessionId": session_id,
            "prompt": [{"type": "text", "text": text}],
            "eval_criteria": eval_criteria,
        });
        if let Some(max_ticks) = max_ticks {
            params["max_ticks"] = json!(max_ticks);
        }
        self.request("session/prompt", params).await
    }

    /// `session/cancel` -> `{cancelled}`.
    pub async fn cancel(&self, session_id: &str) -> Result<Value> {
        self.request("session/cancel", json!({"sessionId": session_id}))
            .await
    }

    /// Subscribe to `session/update` payloads before calling [`prompt`].
    pub fn updates(&self) -> broadcast::Receiver<Value> {
        self.updates.subscribe()
    }

    /// Terminate the harness process. Dropping the bridge also kills it.
    pub async fn kill(&self) {
        let mut child = self.child.lock().await;
        let _ = child.start_kill();
    }
}
