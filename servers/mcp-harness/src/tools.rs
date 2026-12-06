use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::error::{HarnessError, Result};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub input_schema: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolCatalog {
    pub tools: Vec<ToolSpec>,
}

impl ToolCatalog {
    pub fn new(tools: Vec<ToolSpec>) -> Self {
        Self { tools }
    }

    pub fn get(&self, name: &str) -> Option<&ToolSpec> {
        self.tools.iter().find(|t| t.name == name)
    }

    pub fn names(&self) -> Vec<String> {
        self.tools.iter().map(|t| t.name.clone()).collect()
    }
}

#[async_trait]
pub trait ToolBridge: Send + Sync {
    async fn call(&self, name: &str, args: Value) -> Result<Value>;

    async fn list_tools(&self) -> Result<Vec<ToolSpec>> {
        Ok(Vec::new())
    }
}

/// Deterministic bridge used by tests and by `main` when no servers are mounted.
#[derive(Default)]
pub struct MockToolBridge {
    responses: Mutex<HashMap<String, VecDeque<Value>>>,
    tools: Mutex<Vec<ToolSpec>>,
    calls: Mutex<Vec<(String, Value)>>,
}

impl MockToolBridge {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_tool(mut self, spec: ToolSpec) -> Self {
        self.tools.get_mut().expect("tools lock").push(spec);
        self
    }

    pub fn push_response(&self, name: &str, value: Value) {
        self.responses
            .lock()
            .expect("responses lock")
            .entry(name.to_string())
            .or_default()
            .push_back(value);
    }

    pub fn calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().expect("calls lock").clone()
    }
}

#[async_trait]
impl ToolBridge for MockToolBridge {
    async fn call(&self, name: &str, args: Value) -> Result<Value> {
        self.calls
            .lock()
            .expect("calls lock")
            .push((name.to_string(), args.clone()));
        let response = self
            .responses
            .lock()
            .expect("responses lock")
            .get_mut(name)
            .and_then(|queue| queue.pop_front());
        Ok(response.unwrap_or(args))
    }

    async fn list_tools(&self) -> Result<Vec<ToolSpec>> {
        Ok(self.tools.lock().expect("tools lock").clone())
    }
}

/// Live MCP bridge over an rmcp client connected to a child process.
pub struct McpToolBridge {
    service: Arc<rmcp::service::RunningService<rmcp::service::RoleClient, ()>>,
    server_id: String,
}

impl McpToolBridge {
    pub async fn connect_stdio(
        server_id: impl Into<String>,
        command: &str,
        args: &[String],
    ) -> Result<Self> {
        use rmcp::ServiceExt;
        use rmcp::transport::TokioChildProcess;

        let mut cmd = tokio::process::Command::new(command);
        cmd.args(args);
        let transport = TokioChildProcess::new(cmd)
            .map_err(|error| HarnessError::Tool(format!("spawn {command}: {error}")))?;
        let service = ()
            .serve(transport)
            .await
            .map_err(|error| HarnessError::Tool(format!("connect {command}: {error}")))?;
        Ok(Self {
            service: Arc::new(service),
            server_id: server_id.into(),
        })
    }

    pub fn server_id(&self) -> &str {
        &self.server_id
    }
}

fn content_to_value(content: &[rmcp::model::ContentBlock]) -> Value {
    let mut texts = Vec::new();
    for block in content {
        if let rmcp::model::ContentBlock::Text(text) = block {
            texts.push(text.text.clone());
        }
    }
    if texts.len() == 1 {
        Value::String(texts.remove(0))
    } else {
        Value::Array(texts.into_iter().map(Value::String).collect())
    }
}

#[async_trait]
impl ToolBridge for McpToolBridge {
    async fn call(&self, name: &str, args: Value) -> Result<Value> {
        let arguments = match args {
            Value::Object(map) => map,
            Value::Null => Default::default(),
            other => {
                let mut map = serde_json::Map::new();
                map.insert("value".to_string(), other);
                map
            }
        };
        let params =
            rmcp::model::CallToolRequestParams::new(name.to_string()).with_arguments(arguments);
        let result = self
            .service
            .call_tool(params)
            .await
            .map_err(|error| HarnessError::Tool(error.to_string()))?;
        if let Some(structured) = result.structured_content {
            return Ok(structured);
        }
        Ok(content_to_value(&result.content))
    }

    async fn list_tools(&self) -> Result<Vec<ToolSpec>> {
        let page = self
            .service
            .list_tools(None)
            .await
            .map_err(|error| HarnessError::Tool(error.to_string()))?;
        Ok(page
            .tools
            .into_iter()
            .map(|tool| ToolSpec {
                name: tool.name.to_string(),
                description: tool.description.map(|d| d.to_string()).unwrap_or_default(),
                input_schema: Value::Object((*tool.input_schema).clone()),
            })
            .collect())
    }
}

/// Build a catalog from a mounted bridge. Missing tools are not an error.
pub async fn catalog_from_bridge(bridge: &dyn ToolBridge) -> ToolCatalog {
    match bridge.list_tools().await {
        Ok(tools) => ToolCatalog::new(tools),
        Err(_) => ToolCatalog::default(),
    }
}

/// Helper used by the MCP server to describe the harness' own tools.
pub fn harness_tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "harness.spawn".to_string(),
            description: "Spawn a CTM task".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "goal": {"type": "string"},
                    "eval_criteria": {"type": "string"},
                    "target": {"type": "object"},
                    "required_servers": {"type": "array", "items": {"type": "string"}},
                    "max_ticks": {"type": "integer"}
                },
                "required": ["goal", "eval_criteria"]
            }),
        },
        ToolSpec {
            name: "harness.status".to_string(),
            description: "Get task state and tick".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {"task_id": {"type": "string"}},
                "required": ["task_id"]
            }),
        },
        ToolSpec {
            name: "harness.cancel".to_string(),
            description: "Cancel a task and its children".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {"task_id": {"type": "string"}},
                "required": ["task_id"]
            }),
        },
        ToolSpec {
            name: "harness.rewind".to_string(),
            description: "Rewind a task to an earlier tick".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "task_id": {"type": "string"},
                    "to_tick": {"type": "integer"}
                },
                "required": ["task_id", "to_tick"]
            }),
        },
    ]
}

pub fn parse_uuid(value: &Value, field: &str) -> Result<Uuid> {
    let text = value
        .as_str()
        .ok_or_else(|| HarnessError::Invalid(format!("{field} must be a string")))?;
    Uuid::parse_str(text).map_err(|error| HarnessError::Invalid(format!("{field}: {error}")))
}
