use std::collections::HashMap;
use std::time::{Duration, Instant};

use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService};
use rmcp::transport::TokioChildProcess;
use serde::Serialize;
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::error::{McplexError, Result};

#[derive(Debug, Clone, Serialize)]
pub struct ToolInfo {
    pub name: String,
    pub description: Option<String>,
    pub input_schema: Value,
}

struct Entry {
    service: RunningService<RoleClient, ()>,
    last_used: Instant,
}

/// Pool of live MCP clients. Servers are spawned lazily and reaped when idle.
pub struct McpPool {
    entries: Mutex<HashMap<String, Entry>>,
}

impl Default for McpPool {
    fn default() -> Self {
        Self::new()
    }
}

impl McpPool {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub async fn connect_stdio(
        &self,
        id: &str,
        cmd: &str,
        args: &[String],
        env: &HashMap<String, String>,
    ) -> Result<()> {
        let mut command = Command::new(cmd);
        command.args(args);
        for (key, value) in env {
            command.env(key, value);
        }
        let transport =
            TokioChildProcess::new(command).map_err(|e| McplexError::Mcp(e.to_string()))?;
        let service = ().serve(transport).await.map_err(|e| McplexError::Mcp(e.to_string()))?;
        self.entries.lock().await.insert(
            id.to_string(),
            Entry {
                service,
                last_used: Instant::now(),
            },
        );
        Ok(())
    }

    pub async fn list_tools(&self, id: &str) -> Result<Vec<ToolInfo>> {
        let mut entries = self.entries.lock().await;
        let entry = entries
            .get_mut(id)
            .ok_or_else(|| McplexError::Mcp(format!("server {id} is not connected")))?;
        entry.last_used = Instant::now();
        let result = entry
            .service
            .peer()
            .list_tools(None)
            .await
            .map_err(|e| McplexError::Mcp(e.to_string()))?;
        Ok(result
            .tools
            .into_iter()
            .map(|tool| ToolInfo {
                name: tool.name.to_string(),
                description: tool.description.map(|d| d.to_string()),
                input_schema: serde_json::to_value(&tool.input_schema).unwrap_or(Value::Null),
            })
            .collect())
    }

    pub async fn call_tool(&self, id: &str, name: &str, args: Value) -> Result<Value> {
        let mut entries = self.entries.lock().await;
        let entry = entries
            .get_mut(id)
            .ok_or_else(|| McplexError::Mcp(format!("server {id} is not connected")))?;
        entry.last_used = Instant::now();
        let arguments = match args {
            Value::Object(map) => map,
            Value::Null => serde_json::Map::new(),
            other => {
                return Err(McplexError::Mcp(format!(
                    "tool arguments must be a JSON object, got {other}"
                )));
            }
        };
        let params = CallToolRequestParams::new(name.to_string()).with_arguments(arguments);
        let response = entry
            .service
            .peer()
            .call_tool(params)
            .await
            .map_err(|e| McplexError::Mcp(e.to_string()))?;
        Ok(serde_json::to_value(response)?)
    }

    pub async fn disconnect(&self, id: &str) {
        self.entries.lock().await.remove(id);
    }

    pub async fn reap_idle(&self, ttl: Duration) -> usize {
        let mut entries = self.entries.lock().await;
        let before = entries.len();
        entries.retain(|_, entry| entry.last_used.elapsed() < ttl);
        before - entries.len()
    }
}
