use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rmcp::{
    ServiceExt,
    handler::server::wrapper::{Json, Parameters},
    schemars, tool, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::capabilities::router::{Capability, CapabilityRouter, RouteMode};
use crate::error::{McplexError, Result as McplexResult};
use crate::kernel::policy::{Decision, PolicyEngine};
use crate::kernel::pool::McpPool;
use crate::kernel::resources::ResourceStore;
use crate::kernel::wires::WireEngine;
use crate::store::memory::MemStore;
use crate::store::revisions::RevisionLog;
use crate::store::{Activation, Protocol, ServerRow, Store, Transport};

const TABS_KEY: &str = "mcplex.tabs";
const AREAS_KEY: &str = "mcplex.areas";
static NEXT_TAB: AtomicU64 = AtomicU64::new(1);

pub struct SelfMcpState {
    pub store: Arc<dyn Store>,
    pub resources: Arc<ResourceStore>,
    pub pool: Arc<McpPool>,
    pub revisions: RevisionLog,
    pub router: Arc<RwLock<CapabilityRouter>>,
    pub policy: Arc<PolicyEngine>,
    pub wires: Arc<RwLock<WireEngine>>,
}

impl Clone for SelfMcpState {
    fn clone(&self) -> Self {
        Self {
            store: self.store.clone(),
            resources: self.resources.clone(),
            pool: self.pool.clone(),
            revisions: RevisionLog::new(self.store.clone()),
            router: self.router.clone(),
            policy: self.policy.clone(),
            wires: self.wires.clone(),
        }
    }
}

impl SelfMcpState {
    pub async fn in_memory() -> Self {
        let store: Arc<dyn Store> = Arc::new(MemStore::new());
        Self {
            revisions: RevisionLog::new(store.clone()),
            store,
            resources: Arc::new(ResourceStore::new()),
            pool: Arc::new(McpPool::new()),
            router: Arc::new(RwLock::new(CapabilityRouter::new())),
            policy: Arc::new(PolicyEngine::new()),
            wires: Arc::new(RwLock::new(WireEngine::new())),
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct EchoArgs {
    text: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct AddArgs {
    a: i64,
    b: i64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct OpenTabArgs {
    uri: String,
    area: String,
    #[serde(default)]
    focus: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct TabIdArgs {
    tab_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ToggleAreaArgs {
    area: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct InspectTabArgs {
    #[serde(default)]
    tab_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct CaptureTabArgs {
    #[serde(default)]
    tab_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ServerAddArgs {
    id: String,
    name: String,
    protocol: String,
    transport: Value,
    #[serde(default)]
    env_vault_refs: Option<Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ServerUpdateArgs {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    transport: Option<Value>,
    #[serde(default)]
    env_vault_refs: Option<Value>,
    #[serde(default)]
    activation: Option<String>,
    #[serde(default)]
    idle_ttl_secs: Option<i32>,
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ServerRemoveArgs {
    id: String,
    #[serde(default)]
    approved: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ServerIdArgs {
    id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SettingSetArgs {
    key: String,
    value: Value,
    #[serde(default)]
    approved: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct WireCreateArgs {
    source_uri: String,
    target_tool: String,
    arg_template: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct PipeResourceArgs {
    source_uri: String,
    target_tool: String,
    arg_mapping: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct StepsArgs {
    #[serde(default)]
    steps: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct CapabilityRouteArgs {
    capability: String,
    mode: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ClipboardWriteArgs {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    image_base64: Option<String>,
}

#[derive(Clone)]
pub struct CoreServer {
    pub state: SelfMcpState,
}

impl CoreServer {
    pub fn new(state: SelfMcpState) -> Self {
        Self { state }
    }
}

#[tool_router(server_handler)]
impl CoreServer {
    #[tool(description = "Echo the given text back")]
    fn echo(&self, Parameters(EchoArgs { text }): Parameters<EchoArgs>) -> String {
        text
    }

    #[tool(description = "Add two integers")]
    fn add(&self, Parameters(AddArgs { a, b }): Parameters<AddArgs>) -> String {
        (a + b).to_string()
    }

    #[tool(
        name = "mcplex.open_tab",
        description = "Open a tab in a workspace area"
    )]
    pub async fn open_tab(&self, Parameters(args): Parameters<OpenTabArgs>) -> Json<Value> {
        match self.open_tab_inner(args).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.close_tab", description = "Close an open tab")]
    pub async fn close_tab(&self, Parameters(args): Parameters<TabIdArgs>) -> Json<Value> {
        match self.close_tab_inner(&args.tab_id).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.focus_tab", description = "Focus an open tab")]
    pub async fn focus_tab(&self, Parameters(args): Parameters<TabIdArgs>) -> Json<Value> {
        match self.focus_tab_inner(&args.tab_id).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.toggle_area", description = "Toggle a workspace area")]
    pub async fn toggle_area(&self, Parameters(args): Parameters<ToggleAreaArgs>) -> Json<Value> {
        match self.toggle_area_inner(&args.area).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(
        name = "mcplex.inspect_tab_tree",
        description = "Inspect cached tab state"
    )]
    pub async fn inspect_tab_tree(
        &self,
        Parameters(args): Parameters<InspectTabArgs>,
    ) -> Json<Value> {
        match self.inspect_tab_tree_inner(args.tab_id.as_deref()).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(
        name = "mcplex.capture_tab_png",
        description = "Capture a tab as PNG (GUI only)"
    )]
    pub async fn capture_tab_png(
        &self,
        Parameters(args): Parameters<CaptureTabArgs>,
    ) -> Json<Value> {
        let _ = args.tab_id;
        Self::error_json(McplexError::Other(
            "capture_tab_png is only available in the GUI build".to_string(),
        ))
    }

    #[tool(name = "mcplex.server_add", description = "Register an MCP server")]
    pub async fn server_add(&self, Parameters(args): Parameters<ServerAddArgs>) -> Json<Value> {
        match self.server_add_inner(args).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.server_update", description = "Update an MCP server")]
    pub async fn server_update(
        &self,
        Parameters(args): Parameters<ServerUpdateArgs>,
    ) -> Json<Value> {
        match self.server_update_inner(args).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.server_remove", description = "Remove an MCP server")]
    pub async fn server_remove(
        &self,
        Parameters(args): Parameters<ServerRemoveArgs>,
    ) -> Json<Value> {
        match self.server_remove_inner(args).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.server_start", description = "Start an MCP server")]
    pub async fn server_start(&self, Parameters(args): Parameters<ServerIdArgs>) -> Json<Value> {
        match self.server_start_inner(&args.id).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.server_stop", description = "Stop an MCP server")]
    pub async fn server_stop(&self, Parameters(args): Parameters<ServerIdArgs>) -> Json<Value> {
        match self.server_stop_inner(&args.id).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.setting_set", description = "Set a workspace setting")]
    pub async fn setting_set(&self, Parameters(args): Parameters<SettingSetArgs>) -> Json<Value> {
        match self.setting_set_inner(args).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.wire_create", description = "Create a reactive wire")]
    pub async fn wire_create(&self, Parameters(args): Parameters<WireCreateArgs>) -> Json<Value> {
        match self.wire_create_inner(args).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(
        name = "mcplex.pipe_resource",
        description = "Pipe a resource into a tool"
    )]
    pub async fn pipe_resource(
        &self,
        Parameters(args): Parameters<PipeResourceArgs>,
    ) -> Json<Value> {
        match self.pipe_resource_inner(args).await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.undo", description = "Undo workspace revisions")]
    pub async fn undo(&self, Parameters(args): Parameters<StepsArgs>) -> Json<Value> {
        match self.state.revisions.undo(args.steps.unwrap_or(1)).await {
            Ok(applied) => Json(json!({"applied": applied})),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.redo", description = "Redo workspace revisions")]
    pub async fn redo(&self, Parameters(args): Parameters<StepsArgs>) -> Json<Value> {
        match self.state.revisions.redo(args.steps.unwrap_or(1)).await {
            Ok(applied) => Json(json!({"applied": applied})),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(
        name = "mcplex.set_capability_route",
        description = "Route a capability to client or server"
    )]
    pub async fn set_capability_route(
        &self,
        Parameters(args): Parameters<CapabilityRouteArgs>,
    ) -> Json<Value> {
        match self
            .set_capability_route_inner(&args.capability, &args.mode)
            .await
        {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.clipboard_read", description = "Read the clipboard")]
    pub async fn clipboard_read(&self) -> Json<Value> {
        match self.clipboard_read_inner().await {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }

    #[tool(name = "mcplex.clipboard_write", description = "Write the clipboard")]
    pub async fn clipboard_write(
        &self,
        Parameters(args): Parameters<ClipboardWriteArgs>,
    ) -> Json<Value> {
        match self
            .clipboard_write_inner(args.text, args.image_base64)
            .await
        {
            Ok(value) => Json(value),
            Err(error) => Self::error_json(error),
        }
    }
}

impl CoreServer {
    fn error_json(error: McplexError) -> Json<Value> {
        Json(json!({"error": error.to_string()}))
    }

    fn approval_gate(&self, tool: &str, args: &Value, approved: bool) -> Option<Value> {
        match self.state.policy.decide(tool, args) {
            Decision::Allow => None,
            Decision::Ask(_) if approved => None,
            Decision::Ask(reason) => Some(json!({
                "needs_approval": true,
                "reason": reason,
            })),
            Decision::Deny(reason) => Some(json!({
                "error": reason,
                "denied": true,
            })),
        }
    }

    async fn load_tabs(&self) -> McplexResult<Vec<Value>> {
        match self.state.store.get_kv(TABS_KEY).await? {
            Some(Value::Array(items)) => Ok(items),
            _ => Ok(Vec::new()),
        }
    }

    async fn store_tabs(&self, tabs: &[Value]) -> McplexResult<()> {
        self.state.store.set_kv(TABS_KEY, &json!(tabs)).await
    }

    async fn open_tab_inner(&self, args: OpenTabArgs) -> McplexResult<Value> {
        if !matches!(args.area.as_str(), "main" | "secondary" | "bottom") {
            return Err(McplexError::Other(format!("unknown area {}", args.area)));
        }
        let id = format!("tab-{}", NEXT_TAB.fetch_add(1, Ordering::SeqCst));
        let uri = format!("mcplex://tab/{id}");
        let focus = args.focus.unwrap_or(false);
        let mut tabs = self.load_tabs().await?;

        if focus {
            for tab in &mut tabs {
                if let Some(object) = tab.as_object_mut() {
                    object.insert("focus".to_string(), json!(false));
                }
            }
        }

        tabs.push(json!({
            "id": id,
            "uri": uri,
            "content_uri": args.uri,
            "area": args.area,
            "focus": focus,
        }));
        self.store_tabs(&tabs).await?;
        self.state
            .resources
            .upsert(&uri, tabs.last().cloned().unwrap_or(Value::Null))
            .await;
        Ok(json!({"tab_id": id}))
    }

    async fn close_tab_inner(&self, tab_id: &str) -> McplexResult<Value> {
        let mut tabs = self.load_tabs().await?;
        let before = tabs.len();
        let mut closed_uri = None;
        tabs.retain(|tab| {
            let matches = tab.get("id").and_then(Value::as_str) == Some(tab_id);
            if matches {
                closed_uri = tab.get("uri").and_then(Value::as_str).map(str::to_string);
            }
            !matches
        });
        let closed = tabs.len() != before;
        if closed {
            self.store_tabs(&tabs).await?;
            if let Some(uri) = closed_uri {
                self.state.resources.upsert(&uri, Value::Null).await;
            }
        }
        Ok(json!({"ok": closed}))
    }

    async fn focus_tab_inner(&self, tab_id: &str) -> McplexResult<Value> {
        let mut tabs = self.load_tabs().await?;
        let mut found = false;
        for tab in &mut tabs {
            if let Some(object) = tab.as_object_mut() {
                let is_target = object.get("id").and_then(Value::as_str) == Some(tab_id);
                found |= is_target;
                object.insert("focus".to_string(), json!(is_target));
            }
        }
        if found {
            self.store_tabs(&tabs).await?;
        }
        Ok(json!({"ok": found}))
    }

    async fn toggle_area_inner(&self, area: &str) -> McplexResult<Value> {
        if !matches!(area, "secondary" | "bottom") {
            return Err(McplexError::Other(format!("unknown area {area}")));
        }
        let mut areas = match self.state.store.get_kv(AREAS_KEY).await? {
            Some(Value::Object(map)) => map,
            _ => serde_json::Map::new(),
        };
        let current = areas.get(area).and_then(Value::as_bool).unwrap_or(false);
        let visible = !current;
        areas.insert(area.to_string(), json!(visible));
        self.state
            .store
            .set_kv(AREAS_KEY, &Value::Object(areas))
            .await?;
        Ok(json!({"visible": visible}))
    }

    async fn inspect_tab_tree_inner(&self, tab_id: Option<&str>) -> McplexResult<Value> {
        let tabs = self.load_tabs().await?;
        let tree: Vec<Value> = match tab_id {
            Some(id) => tabs
                .into_iter()
                .filter(|tab| tab.get("id").and_then(Value::as_str) == Some(id))
                .collect(),
            None => tabs,
        };
        Ok(json!({"tree": tree}))
    }

    async fn server_add_inner(&self, args: ServerAddArgs) -> McplexResult<Value> {
        let protocol = parse_protocol(&args.protocol)?;
        let transport = parse_transport(args.transport)?;
        let row = ServerRow {
            id: args.id,
            name: args.name,
            protocol,
            transport,
            env_vault_refs: args.env_vault_refs.unwrap_or(Value::Null),
            activation: Activation::OnDemand,
            idle_ttl_secs: 300,
            enabled: true,
        };
        self.state.store.upsert_server(&row).await?;
        Ok(json!({"ok": true}))
    }

    async fn server_update_inner(&self, args: ServerUpdateArgs) -> McplexResult<Value> {
        let mut row = self
            .state
            .store
            .get_server(&args.id)
            .await?
            .ok_or_else(|| McplexError::Other(format!("unknown server {}", args.id)))?;

        if let Some(name) = args.name {
            row.name = name;
        }
        if let Some(protocol) = args.protocol {
            row.protocol = parse_protocol(&protocol)?;
        }
        if let Some(transport) = args.transport {
            row.transport = parse_transport(transport)?;
        }
        if let Some(env_vault_refs) = args.env_vault_refs {
            row.env_vault_refs = env_vault_refs;
        }
        if let Some(activation) = args.activation {
            row.activation = serde_json::from_value(Value::String(activation))
                .map_err(|error| McplexError::Other(format!("invalid activation: {error}")))?;
        }
        if let Some(idle_ttl_secs) = args.idle_ttl_secs {
            row.idle_ttl_secs = idle_ttl_secs;
        }
        if let Some(enabled) = args.enabled {
            row.enabled = enabled;
        }

        self.state.store.upsert_server(&row).await?;
        Ok(json!({"ok": true}))
    }

    async fn server_remove_inner(&self, args: ServerRemoveArgs) -> McplexResult<Value> {
        if let Some(blocked) = self.approval_gate(
            "mcplex.server_remove",
            &json!({"id": args.id}),
            args.approved,
        ) {
            return Ok(blocked);
        }
        let removed = self.state.store.remove_server(&args.id).await?;
        self.state.pool.disconnect(&args.id).await;
        Ok(json!({"ok": removed}))
    }

    async fn server_start_inner(&self, id: &str) -> McplexResult<Value> {
        let row = self
            .state
            .store
            .get_server(id)
            .await?
            .ok_or_else(|| McplexError::Other(format!("unknown server {id}")))?;
        match &row.transport {
            Transport::Stdio { cmd, args, env } => {
                self.state.pool.connect_stdio(id, cmd, args, env).await?;
            }
            Transport::Http { url } => {
                return Err(McplexError::Other(format!(
                    "http transport is not wired yet: {url}"
                )));
            }
        }
        Ok(json!({"ok": true}))
    }

    async fn server_stop_inner(&self, id: &str) -> McplexResult<Value> {
        self.state.pool.disconnect(id).await;
        Ok(json!({"ok": true}))
    }

    async fn setting_set_inner(&self, args: SettingSetArgs) -> McplexResult<Value> {
        if let Some(blocked) = self.approval_gate(
            "mcplex.setting_set",
            &json!({"key": args.key, "value": args.value}),
            args.approved,
        ) {
            return Ok(blocked);
        }
        let before = self.state.store.get_kv(&args.key).await?;
        self.state.store.set_kv(&args.key, &args.value).await?;
        self.state
            .revisions
            .record(
                "mcp",
                "mcplex.setting_set",
                &format!("mcplex://kv/{}", args.key),
                before.as_ref(),
                Some(&args.value),
            )
            .await?;
        Ok(json!({"ok": true}))
    }

    async fn wire_create_inner(&self, args: WireCreateArgs) -> McplexResult<Value> {
        let id = self.state.wires.write().await.create_wire(
            args.source_uri.clone(),
            args.target_tool,
            args.arg_template,
        );
        self.state.resources.subscribe(&args.source_uri).await;
        Ok(json!({"wire_id": id}))
    }

    async fn pipe_resource_inner(&self, args: PipeResourceArgs) -> McplexResult<Value> {
        let id = self.state.wires.write().await.pipe_resource(
            args.source_uri.clone(),
            args.target_tool,
            args.arg_mapping,
        );
        self.state.resources.subscribe(&args.source_uri).await;
        Ok(json!({"pipe_id": id}))
    }

    async fn set_capability_route_inner(
        &self,
        capability: &str,
        mode: &str,
    ) -> McplexResult<Value> {
        let capability = Capability::parse(capability)
            .ok_or_else(|| McplexError::Other(format!("unknown capability {capability}")))?;
        let mode = RouteMode::parse(mode)
            .ok_or_else(|| McplexError::Other(format!("unknown route mode {mode}")))?;
        self.state.router.write().await.set(capability, mode);
        Ok(json!({"ok": true}))
    }

    async fn clipboard_read_inner(&self) -> McplexResult<Value> {
        let mode = self.state.router.read().await.get(Capability::Clipboard);
        match mode {
            RouteMode::Client => client_clipboard_read().await,
            RouteMode::Server => match self.mounted_clipboard("clipboard.read", json!({})).await? {
                Some(value) => Ok(value),
                None => Err(McplexError::Other(
                    "no mounted server provides clipboard.read".to_string(),
                )),
            },
            RouteMode::Bridged => {
                match self.mounted_clipboard("clipboard.read", json!({})).await? {
                    Some(value) => Ok(value),
                    None => client_clipboard_read().await,
                }
            }
        }
    }

    async fn clipboard_write_inner(
        &self,
        text: Option<String>,
        image_base64: Option<String>,
    ) -> McplexResult<Value> {
        let mode = self.state.router.read().await.get(Capability::Clipboard);
        match mode {
            RouteMode::Client => client_clipboard_write(text, image_base64).await,
            RouteMode::Server => {
                let payload = clipboard_payload(&text, &image_base64);
                match self.mounted_clipboard("clipboard.write", payload).await? {
                    Some(value) => Ok(value),
                    None => Err(McplexError::Other(
                        "no mounted server provides clipboard.write".to_string(),
                    )),
                }
            }
            RouteMode::Bridged => {
                let payload = clipboard_payload(&text, &image_base64);
                match self.mounted_clipboard("clipboard.write", payload).await? {
                    Some(value) => Ok(value),
                    None => client_clipboard_write(text, image_base64).await,
                }
            }
        }
    }

    async fn mounted_clipboard(&self, tool: &str, args: Value) -> McplexResult<Option<Value>> {
        let servers = self.state.store.list_servers().await?;
        for server in servers {
            if let Ok(result) = self
                .state
                .pool
                .call_tool(&server.id, tool, args.clone())
                .await
            {
                return Ok(Some(normalize_tool_result(result)));
            }
        }
        Ok(None)
    }
}

fn parse_protocol(value: &str) -> McplexResult<Protocol> {
    serde_json::from_value(Value::String(value.to_string()))
        .map_err(|error| McplexError::Other(format!("invalid protocol {value}: {error}")))
}

fn parse_transport(value: Value) -> McplexResult<Transport> {
    serde_json::from_value(value)
        .map_err(|error| McplexError::Other(format!("invalid transport: {error}")))
}

fn clipboard_payload(text: &Option<String>, image_base64: &Option<String>) -> Value {
    let mut payload = serde_json::Map::new();
    if let Some(text) = text {
        payload.insert("text".to_string(), json!(text));
    }
    if let Some(image) = image_base64 {
        payload.insert("image_base64".to_string(), json!(image));
    }
    Value::Object(payload)
}

fn normalize_tool_result(result: Value) -> Value {
    if let Some(content) = result.get("content").and_then(Value::as_array) {
        for item in content {
            if item.get("type").and_then(Value::as_str) == Some("text")
                && let Some(text) = item.get("text").and_then(Value::as_str)
                && let Ok(parsed) = serde_json::from_str::<Value>(text)
            {
                return parsed;
            }
        }
    }
    result
}

#[cfg(target_os = "macos")]
async fn client_clipboard_read() -> McplexResult<Value> {
    let output = tokio::process::Command::new("pbpaste").output().await?;
    if !output.status.success() {
        return Err(McplexError::Other(
            "pbpaste failed to read the clipboard".to_string(),
        ));
    }
    Ok(json!({
        "text": String::from_utf8_lossy(&output.stdout).to_string(),
    }))
}

#[cfg(not(target_os = "macos"))]
async fn client_clipboard_read() -> McplexResult<Value> {
    Err(McplexError::Other(
        "client clipboard is only supported on macOS".to_string(),
    ))
}

#[cfg(target_os = "macos")]
async fn client_clipboard_write(
    text: Option<String>,
    image_base64: Option<String>,
) -> McplexResult<Value> {
    use tokio::io::AsyncWriteExt;

    if image_base64.is_some() {
        return Err(McplexError::Other(
            "client clipboard image writes are not supported".to_string(),
        ));
    }
    let text = text.ok_or_else(|| {
        McplexError::Other("text is required for client clipboard write".to_string())
    })?;

    let mut child = tokio::process::Command::new("pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).await?;
    }
    let status = child.wait().await?;
    if !status.success() {
        return Err(McplexError::Other(
            "pbcopy failed to write the clipboard".to_string(),
        ));
    }
    Ok(json!({"ok": true}))
}

#[cfg(not(target_os = "macos"))]
async fn client_clipboard_write(
    _text: Option<String>,
    _image_base64: Option<String>,
) -> McplexResult<Value> {
    Err(McplexError::Other(
        "client clipboard is only supported on macOS".to_string(),
    ))
}

pub async fn run_stdio() -> anyhow::Result<()> {
    run_stdio_with_state(SelfMcpState::in_memory().await).await
}

pub async fn run_stdio_with_state(state: SelfMcpState) -> anyhow::Result<()> {
    let service = CoreServer::new(state)
        .serve(rmcp::transport::stdio())
        .await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn open_tab_and_inspect_round_trip() {
        let state = SelfMcpState::in_memory().await;
        let server = CoreServer::new(state.clone());

        let opened = server
            .open_tab(Parameters(OpenTabArgs {
                uri: "ui://surface/1".to_string(),
                area: "main".to_string(),
                focus: Some(true),
            }))
            .await
            .0;
        let tab_id = opened["tab_id"].as_str().unwrap().to_string();

        let resource = state
            .resources
            .get(&format!("mcplex://tab/{tab_id}"))
            .await
            .expect("tab resource should exist");
        assert_eq!(resource["id"], tab_id);
        assert_eq!(resource["focus"], true);

        let inspected = server
            .inspect_tab_tree(Parameters(InspectTabArgs {
                tab_id: Some(tab_id.clone()),
            }))
            .await
            .0;
        assert_eq!(inspected["tree"][0]["id"], tab_id);

        let toggled = server
            .toggle_area(Parameters(ToggleAreaArgs {
                area: "bottom".to_string(),
            }))
            .await
            .0;
        assert_eq!(toggled["visible"], true);

        let closed = server
            .close_tab(Parameters(TabIdArgs {
                tab_id: tab_id.clone(),
            }))
            .await
            .0;
        assert_eq!(closed["ok"], true);

        let inspected = server
            .inspect_tab_tree(Parameters(InspectTabArgs { tab_id: None }))
            .await
            .0;
        assert_eq!(inspected["tree"], json!([]));
    }

    #[tokio::test]
    async fn policy_gate_returns_needs_approval() {
        let state = SelfMcpState::in_memory().await;
        let server = CoreServer::new(state);

        let response = server
            .server_remove(Parameters(ServerRemoveArgs {
                id: "calc".to_string(),
                approved: false,
            }))
            .await
            .0;
        assert_eq!(response["needs_approval"], true);
    }

    #[tokio::test]
    async fn headless_capture_returns_json_error() {
        let state = SelfMcpState::in_memory().await;
        let server = CoreServer::new(state);

        let response = server
            .capture_tab_png(Parameters(CaptureTabArgs { tab_id: None }))
            .await
            .0;
        assert!(response["error"].as_str().unwrap().contains("GUI"));
    }
}
