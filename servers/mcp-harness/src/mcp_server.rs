use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};

use crate::a2a::state_name;
use crate::ctm::{Ctm, SpawnRequest};
use crate::error::{HarnessError, Result};
use crate::models::AgentTarget;
use crate::tools::{harness_tool_specs, parse_uuid};
use serde_json::{Value, json};

pub struct HarnessMcp {
    ctm: Arc<Ctm>,
}

impl HarnessMcp {
    pub fn new(ctm: Arc<Ctm>) -> Self {
        Self { ctm }
    }

    async fn dispatch(&self, name: &str, args: Value) -> Result<Value> {
        match name {
            "harness.spawn" => {
                let goal = args
                    .get("goal")
                    .and_then(Value::as_str)
                    .ok_or_else(|| HarnessError::Invalid("goal is required".to_string()))?;
                let eval_criteria = args
                    .get("eval_criteria")
                    .and_then(Value::as_str)
                    .unwrap_or("task completed");
                let target = args
                    .get("target")
                    .and_then(|value| serde_json::from_value::<AgentTarget>(value.clone()).ok());
                let required_servers = args
                    .get("required_servers")
                    .and_then(|value| serde_json::from_value::<Vec<String>>(value.clone()).ok())
                    .unwrap_or_default();
                let max_ticks = args
                    .get("max_ticks")
                    .and_then(Value::as_u64)
                    .map(|v| v as u32);
                let request = SpawnRequest {
                    goal: goal.to_string(),
                    eval_criteria: eval_criteria.to_string(),
                    target,
                    required_servers,
                    max_ticks,
                    parent: None,
                    metadata: json!({"source": "mcp"}),
                };
                let id = self.ctm.spawn(request).await?;
                Ok(json!({"task_id": id}))
            }
            "harness.status" => {
                let id = parse_uuid(args.get("task_id").unwrap_or(&Value::Null), "task_id")?;
                match self.ctm.status(id).await? {
                    Some((state, tick)) => Ok(json!({"state": state_name(state), "tick": tick})),
                    None => Err(HarnessError::NotFound(format!("task {id}"))),
                }
            }
            "harness.cancel" => {
                let id = parse_uuid(args.get("task_id").unwrap_or(&Value::Null), "task_id")?;
                let ok = self.ctm.cancel(id).await?;
                Ok(json!({"ok": ok}))
            }
            "harness.rewind" => {
                let id = parse_uuid(args.get("task_id").unwrap_or(&Value::Null), "task_id")?;
                let to_tick = args
                    .get("to_tick")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| HarnessError::Invalid("to_tick is required".to_string()))?
                    as u32;
                let ok = self.ctm.rewind(id, to_tick).await?;
                Ok(json!({"ok": ok}))
            }
            other => Err(HarnessError::Invalid(format!("unknown tool {other}"))),
        }
    }
}

impl ServerHandler for HarnessMcp {
    fn get_info(&self) -> InitializeResult {
        let capabilities = ServerCapabilities::builder().enable_tools().build();
        InitializeResult::new(capabilities).with_server_info(Implementation::new(
            "mcp-harness",
            env!("CARGO_PKG_VERSION"),
        ))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, McpError> {
        let tools = harness_tool_specs()
            .into_iter()
            .map(|spec| {
                let schema = spec.input_schema.as_object().cloned().unwrap_or_default();
                Tool::new(spec.name, spec.description, schema)
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, McpError> {
        let name = request.name.to_string();
        let args = request.arguments.map(Value::Object).unwrap_or(Value::Null);
        match self.dispatch(&name, args).await {
            Ok(value) => {
                let text = value.to_string();
                let mut result = CallToolResult::success(vec![ContentBlock::text(text)]);
                if value.is_object() {
                    result.structured_content = Some(value);
                }
                Ok(CallToolResponse::Complete(result))
            }
            Err(error) => Ok(CallToolResponse::Complete(CallToolResult::error(vec![
                ContentBlock::text(error.to_string()),
            ]))),
        }
    }
}

pub async fn serve_stdio(ctm: Arc<Ctm>) -> Result<()> {
    use rmcp::ServiceExt;
    let service = HarnessMcp::new(ctm);
    let running = service
        .serve(rmcp::transport::io::stdio())
        .await
        .map_err(|error| HarnessError::Tool(format!("mcp initialize: {error}")))?;
    running
        .waiting()
        .await
        .map_err(|error| HarnessError::Tool(format!("mcp server: {error}")))?;
    Ok(())
}
