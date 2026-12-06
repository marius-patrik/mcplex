//! `UiState`: tabs, areas, the static tool catalog, resources, session updates, the omnibar FSM
//! and the approval gate. Everything here is plain data plus methods; the view reads it and the
//! headless scripts drive it through [`UiState::handle_key`].

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::ui::omnibar::{OmniMode, OmniPhase, Omnibar};

pub const AREAS: [&str; 3] = ["main", "secondary", "bottom"];

/// Events the ACP bridge (or any producer) sends into the shell.
#[derive(Clone, Debug)]
pub enum UiEvent {
    OpenTab { uri: String, area: String, focus: bool },
    CloseTab(String),
    FocusTab(String),
    ToggleArea(String),
    ResourcePatch { uri: String, patch: Value },
    SessionUpdate(Value),
}

/// One advertised tool and whether dispatching it needs approval.
#[derive(Clone, Debug)]
pub struct ToolSpec {
    pub name: String,
    pub schema: Value,
    pub approval: bool,
}

impl ToolSpec {
    fn new(name: &str, schema: Value, approval: bool) -> Self {
        ToolSpec { name: name.to_string(), schema, approval }
    }

    /// The `inputSchema.properties` names, in declaration order.
    pub fn property_names(&self) -> Vec<String> {
        self.schema
            .get("properties")
            .and_then(Value::as_object)
            .map(|props| props.keys().cloned().collect())
            .unwrap_or_default()
    }
}

/// What a tab displays.
#[derive(Clone, Debug)]
pub struct Tab {
    pub id: String,
    pub uri: String,
    pub kind: String,
    pub title: String,
    pub area: String,
    /// The `<id>` in `ui://surface/<id>` or `task://<id>`.
    pub resource_id: Option<String>,
    pub surface: Value,
    pub body: String,
}

/// A dispatched tool call, kept so the approval gate can complete it.
#[derive(Clone, Debug)]
pub struct DispatchedCall {
    pub tool: String,
    pub args: Value,
    pub preview: String,
    pub approved: bool,
}

/// A pending permission request. `call` is present for Ask-policy tools; it is absent for an
/// `input_required` session update, which only carries a question.
#[derive(Clone, Debug)]
pub struct Approval {
    pub request_id: String,
    pub question: String,
    pub call: Option<DispatchedCall>,
}

/// The harness task viewer's accumulated session state.
#[derive(Clone, Debug, Default)]
pub struct TaskView {
    pub id: String,
    pub status: String,
    pub lines: Vec<String>,
    pub plan: Vec<String>,
    pub diffs: Vec<String>,
    pub tool_calls: Vec<String>,
}

pub struct UiState {
    pub tabs: Vec<Tab>,
    pub active: HashMap<String, String>,
    pub next_tab: u64,
    pub tools: Vec<ToolSpec>,
    pub servers: Vec<String>,
    pub omnibar: Omnibar,
    pub visible: HashMap<String, bool>,
    pub approval: Option<Approval>,
    pub transcript: Vec<String>,
    pub last_dispatch: Option<DispatchedCall>,
    pub task: TaskView,
}

impl Default for UiState {
    fn default() -> Self {
        let mut active = HashMap::new();
        let mut visible = HashMap::new();
        for area in AREAS {
            visible.insert(area.to_string(), true);
        }
        let mut state = UiState {
            tabs: Vec::new(),
            active: HashMap::new(),
            next_tab: 0,
            tools: default_tools(),
            servers: vec![
                "calc".into(),
                "gateway".into(),
                "harness".into(),
                "mcp-ui".into(),
            ],
            omnibar: Omnibar::default(),
            visible,
            approval: None,
            transcript: Vec::new(),
            last_dispatch: None,
            task: TaskView {
                id: "session".into(),
                status: "working".into(),
                ..TaskView::default()
            },
        };
        let servers = state.open_tab("mcplex://servers", "main", true);
        active.insert("main".into(), servers);
        let settings = state.open_tab("mcplex://settings", "secondary", false);
        active.insert("secondary".into(), settings);
        let task = state.open_tab("task://session", "bottom", false);
        active.insert("bottom".into(), task);
        state.active = active;
        state
    }
}

fn default_tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec::new(
            "read_file",
            json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
            false,
        ),
        ToolSpec::new(
            "write_file",
            json!({"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]}),
            true,
        ),
        ToolSpec::new(
            "run_command",
            json!({"type":"object","properties":{"command":{"type":"string"}},"required":["command"]}),
            true,
        ),
        ToolSpec::new(
            "harness.spawn",
            json!({"type":"object","properties":{"goal":{"type":"string"}},"required":["goal"]}),
            false,
        ),
        ToolSpec::new(
            "harness.status",
            json!({"type":"object","properties":{"task_id":{"type":"string"}},"required":["task_id"]}),
            false,
        ),
        ToolSpec::new(
            "harness.cancel",
            json!({"type":"object","properties":{"task_id":{"type":"string"}},"required":["task_id"]}),
            false,
        ),
        ToolSpec::new(
            "harness.rewind",
            json!({"type":"object","properties":{"task_id":{"type":"string"},"to_tick":{"type":"number"}},"required":["task_id","to_tick"]}),
            false,
        ),
    ]
}

fn normalize_area(area: &str) -> String {
    match area {
        "secondary" | "bottom" | "main" => area.to_string(),
        _ => "main".to_string(),
    }
}

/// Classify a URI into `(kind, title, resource_id)`.
fn classify(uri: &str) -> (String, String, Option<String>) {
    if uri == "mcplex://settings" {
        return ("settings".into(), "Settings".into(), None);
    }
    if uri == "mcplex://servers" {
        return ("servers".into(), "Servers".into(), None);
    }
    if uri == "mcplex://tools" {
        return ("tools".into(), "Tools".into(), None);
    }
    if let Some(id) = uri.strip_prefix("ui://surface/") {
        return ("surface".into(), format!("Surface {id}"), Some(id.to_string()));
    }
    if let Some(id) = uri.strip_prefix("task://") {
        return ("task".into(), format!("Task {id}"), Some(id.to_string()));
    }
    if let Some(id) = uri.strip_prefix("artifact://") {
        return ("artifact".into(), format!("Artifact {id}"), Some(id.to_string()));
    }
    ("json".into(), uri.to_string(), None)
}

impl UiState {
    pub fn log(&mut self, message: impl Into<String>) {
        let message = message.into();
        println!("[ui] {message}");
        self.transcript.push(message);
        if self.transcript.len() > 400 {
            self.transcript.remove(0);
        }
    }

    pub fn tool(&self, name: &str) -> Option<&ToolSpec> {
        self.tools.iter().find(|t| t.name == name)
    }

    pub fn is_visible(&self, area: &str) -> bool {
        self.visible.get(area).copied().unwrap_or(true)
    }

    pub fn active_tab(&self, area: &str) -> Option<&Tab> {
        let id = self.active.get(area)?;
        self.tabs.iter().find(|t| &t.id == id)
    }

    pub fn tab(&self, id: &str) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    /// Open (or focus) `uri` in `area`, returning the stable tab id.
    pub fn open_tab(&mut self, uri: &str, area: &str, focus: bool) -> String {
        let area = normalize_area(area);
        if let Some(existing) = self
            .tabs
            .iter()
            .find(|t| t.uri == uri && t.area == area)
            .map(|t| t.id.clone())
        {
            if focus {
                self.focus_tab(&existing);
            }
            return existing;
        }

        let (kind, title, resource_id) = classify(uri);
        let id = format!("tab-{}", self.next_tab);
        self.next_tab += 1;
        let surface = if kind == "surface" {
            let rid = resource_id.clone().unwrap_or_default();
            json!({
                "type": "surface",
                "id": rid,
                "title": title,
                "ops": [],
            })
        } else {
            Value::Null
        };
        let body = if kind == "surface" {
            surface_body(&surface)
        } else {
            String::new()
        };
        self.tabs.push(Tab {
            id: id.clone(),
            uri: uri.to_string(),
            kind: kind.clone(),
            title,
            area: area.clone(),
            resource_id,
            surface,
            body,
        });
        self.active.insert(area.clone(), id.clone());
        self.log(format!("tab.open {uri} area={area} id={id} kind={kind}"));
        id
    }

    pub fn close_tab(&mut self, id: &str) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let tab = self.tabs.remove(pos);
        self.log(format!("tab.close {id} uri={}", tab.uri));
        if self.active.get(&tab.area).map(String::as_str) == Some(id) {
            let replacement = self
                .tabs
                .iter()
                .rev()
                .find(|t| t.area == tab.area)
                .map(|t| t.id.clone());
            match replacement {
                Some(next) => {
                    self.active.insert(tab.area.clone(), next);
                }
                None => {
                    self.active.remove(&tab.area);
                }
            }
        }
    }

    pub fn focus_tab(&mut self, id: &str) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else {
            return;
        };
        let area = tab.area.clone();
        self.active.insert(area.clone(), id.to_string());
        if self.omnibar.phase == OmniPhase::Closed {
            self.omnibar.mode = OmniMode::TabBound;
        }
        self.log(format!("tab.focus {id} area={area}"));
    }

    pub fn toggle_area(&mut self, area: &str) {
        let area = normalize_area(area);
        if area == "main" {
            return;
        }
        let now = !self.is_visible(&area);
        self.visible.insert(area.clone(), now);
        self.log(format!("area.toggle {area} visible={now}"));
    }

    pub fn open_error(&mut self, message: impl Into<String>) -> String {
        let message = message.into();
        let id = format!("tab-{}", self.next_tab);
        self.next_tab += 1;
        let title = "Error".to_string();
        self.tabs.push(Tab {
            id: id.clone(),
            uri: format!("error://{id}"),
            kind: "error".into(),
            title,
            area: "main".into(),
            resource_id: None,
            surface: Value::Null,
            body: message.clone(),
        });
        self.active.insert("main".into(), id.clone());
        self.log(format!("viewer.error {message}"));
        id
    }

    /// RFC 6902 patch on a surface tab; unknown ids open an error viewer instead of panicking.
    pub fn apply_resource_patch(&mut self, uri: &str, patch: &Value) {
        let Some(idx) = self
            .tabs
            .iter()
            .position(|t| t.uri == uri && t.kind == "surface")
        else {
            self.log(format!("surface.patch.unknown {uri}"));
            self.open_error(format!("resource patch for unknown surface: {uri}"));
            return;
        };
        let ops_value = patch
            .get("ops")
            .or_else(|| patch.get("patch"))
            .cloned()
            .unwrap_or_else(|| patch.clone());
        let parsed: Result<json_patch::Patch, _> = serde_json::from_value(ops_value);
        let mut doc = self.tabs[idx].surface.clone();
        match parsed {
            Ok(ops) => match json_patch::patch(&mut doc, &ops.0) {
                Ok(()) => {
                    self.tabs[idx].surface = doc;
                    self.tabs[idx].body = surface_body(&self.tabs[idx].surface);
                    let id = self.tabs[idx]
                        .resource_id
                        .clone()
                        .unwrap_or_else(|| tile_id(uri));
                    self.log(format!("surface.patch {id} applied={}", ops.0.len()));
                }
                Err(error) => {
                    let message = format!("patch failed for {uri}: {error}");
                    self.tabs[idx].kind = "error".into();
                    self.tabs[idx].body = message.clone();
                    self.log(format!("surface.patch.error {message}"));
                }
            },
            Err(error) => {
                let message = format!("invalid patch for {uri}: {error}");
                self.tabs[idx].kind = "error".into();
                self.tabs[idx].body = message.clone();
                self.log(format!("surface.patch.error {message}"));
            }
        }
    }

    /// Apply an ACP `SessionUpdate`, refreshing the task viewer. Unknown types are ignored.
    pub fn apply_session_update(&mut self, update: &Value) {
        let ty = update.get("type").and_then(Value::as_str).unwrap_or("");
        match ty {
            "thought" => {
                let text = update.get("text").and_then(Value::as_str).unwrap_or("");
                self.task.lines.push(format!("thought: {text}"));
                self.ensure_task_tab();
                self.log(format!("task.thought {text}"));
            }
            "plan" => {
                let nodes = update
                    .get("nodes")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                self.task.plan = nodes
                    .iter()
                    .map(|n| {
                        let id = n.get("id").and_then(Value::as_str).unwrap_or("?");
                        let goal = n.get("goal").and_then(Value::as_str).unwrap_or("");
                        format!("{id}: {goal}")
                    })
                    .collect();
                self.task.lines.push(format!("plan: {} nodes", nodes.len()));
                self.ensure_task_tab();
                self.log(format!("task.plan nodes={}", nodes.len()));
            }
            "diff" => {
                let uri = update.get("uri").and_then(Value::as_str).unwrap_or("");
                self.task.diffs.push(uri.to_string());
                self.task.lines.push(format!("diff: {uri}"));
                self.ensure_task_tab();
                self.log(format!("task.diff {uri}"));
            }
            "tool_call" => {
                let name = update.get("name").and_then(Value::as_str).unwrap_or("");
                let status = update.get("status").and_then(Value::as_str).unwrap_or("");
                let id = update.get("id").and_then(Value::as_str).unwrap_or("");
                self.task
                    .tool_calls
                    .push(format!("{name} [{status}] {id}"));
                self.task.lines.push(format!("tool_call: {name} {status}"));
                self.ensure_task_tab();
                self.log(format!("task.tool_call {name} {status}"));
            }
            "input_required" => {
                let request_id = update
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or("input-required")
                    .to_string();
                let question = update
                    .get("question")
                    .and_then(Value::as_str)
                    .unwrap_or("Input required")
                    .to_string();
                self.task.lines.push(format!("input_required: {question}"));
                self.ensure_task_tab();
                self.approval = Some(Approval {
                    request_id: request_id.clone(),
                    question: question.clone(),
                    call: None,
                });
                self.omnibar.phase = OmniPhase::Approval;
                self.omnibar.mode = OmniMode::ApprovalGate;
                self.log(format!("approval.pending {request_id} {question}"));
            }
            "completed" => {
                let summary = update.get("summary").and_then(Value::as_str).unwrap_or("");
                self.task.status = "completed".into();
                self.task.lines.push(format!("completed: {summary}"));
                self.ensure_task_tab();
                self.log(format!("task.completed {summary}"));
            }
            "failed" => {
                let error = update.get("error").and_then(Value::as_str).unwrap_or("");
                self.task.status = "failed".into();
                self.task.lines.push(format!("failed: {error}"));
                self.ensure_task_tab();
                self.log(format!("task.failed {error}"));
            }
            _ => {}
        }
    }

    fn ensure_task_tab(&mut self) {
        let uri = format!("task://{}", self.task.id);
        if self.tabs.iter().any(|t| t.kind == "task") {
            return;
        }
        self.open_tab(&uri, "bottom", false);
    }

    /// Start stepping a tool's arguments by name.
    pub fn begin_tool_by_name(&mut self, name: &str) {
        let Some(spec) = self.tool(name).cloned() else {
            self.open_error(format!("unknown tool: {name}"));
            return;
        };
        let names = spec.property_names();
        self.omnibar.begin_tool(&spec.name, names);
        self.log(format!(
            "omnibar.args tool={} step={} preview={}",
            spec.name, self.omnibar.arg_index, self.omnibar.preview
        ));
    }

    /// Enter on the command step: slash commands, `>` search, or a tool name.
    pub fn submit_command(&mut self) {
        let raw = self.omnibar.input.trim().to_string();
        if raw.is_empty() {
            self.omnibar.close();
            self.log("omnibar.close empty");
            return;
        }

        if let Some(rest) = raw.strip_prefix('/') {
            let mut parts = rest.split_whitespace();
            let command = parts.next().unwrap_or("");
            let argument = parts.next();
            let handled = match command {
                "servers" => {
                    self.open_tab("mcplex://servers", "main", true);
                    true
                }
                "settings" => {
                    self.open_tab("mcplex://settings", "main", true);
                    true
                }
                "tools" => {
                    self.open_tab("mcplex://tools", "main", true);
                    true
                }
                "surface" => {
                    let id = argument.unwrap_or("default");
                    self.open_tab(&format!("ui://surface/{id}"), "main", true);
                    true
                }
                other if self.tool(other).is_some() => {
                    self.begin_tool_by_name(other);
                    true
                }
                other => {
                    self.open_error(format!("unknown slash command: /{other}"));
                    true
                }
            };
            if handled {
                if self.omnibar.phase == OmniPhase::Command {
                    self.omnibar.last_output = format!("dispatched /{command}");
                    self.omnibar.phase = OmniPhase::Dispatched;
                }
                self.log(format!("omnibar.dispatch /{command}"));
            }
            return;
        }

        if let Some(query) = raw.strip_prefix('>') {
            let query = query.trim().to_lowercase();
            let found = self
                .tools
                .iter()
                .find(|t| t.name.to_lowercase().contains(&query))
                .map(|t| t.name.clone());
            match found {
                Some(name) => {
                    self.begin_tool_by_name(&name);
                    self.log(format!("omnibar.search {query} -> {name}"));
                }
                None => {
                    self.open_error(format!("no tool matches >{query}"));
                }
            }
            return;
        }

        if let Some(name) = self
            .tools
            .iter()
            .find(|t| t.name == raw)
            .map(|t| t.name.clone())
        {
            self.begin_tool_by_name(&name);
            return;
        }

        // Plain text is an agent prompt; the ACP bridge consumes it separately.
        self.omnibar.last_output = format!("prompt: {raw}");
        self.omnibar.phase = OmniPhase::Dispatched;
        self.log(format!("omnibar.prompt {raw}"));
    }

    /// Enter on the confirm step: dispatch or park for approval.
    pub fn dispatch_preview(&mut self) {
        let tool = self.omnibar.tool.clone().unwrap_or_default();
        if tool.is_empty() {
            self.omnibar.close();
            return;
        }
        let call = DispatchedCall {
            tool: tool.clone(),
            args: self.omnibar.args_json(),
            preview: self.omnibar.preview.clone(),
            approved: false,
        };
        if self.tool(&tool).map(|t| t.approval).unwrap_or(false) {
            self.approval = Some(Approval {
                request_id: format!("req-{}", self.next_tab),
                question: format!("Allow {tool}?"),
                call: Some(call),
            });
            self.omnibar.phase = OmniPhase::Approval;
            self.omnibar.mode = OmniMode::ApprovalGate;
            self.log(format!("approval.pending {tool} {}", self.omnibar.preview));
        } else {
            self.complete_dispatch(call);
        }
    }

    fn complete_dispatch(&mut self, mut call: DispatchedCall) {
        call.approved = true;
        self.omnibar.last_output = format!("dispatched {}", call.preview);
        self.omnibar.phase = OmniPhase::Dispatched;
        self.log(format!("dispatched {}", call.preview));
        self.last_dispatch = Some(call);
    }

    /// Approve the pending request; an Ask-policy call is dispatched.
    pub fn approve(&mut self) {
        let Some(approval) = self.approval.take() else {
            return;
        };
        match approval.call {
            Some(call) => {
                self.log(format!("approval.approve {}", approval.request_id));
                self.complete_dispatch(call);
            }
            None => {
                self.log(format!("approval.approve {}", approval.request_id));
                self.omnibar.phase = OmniPhase::Dispatched;
            }
        }
    }

    /// Reject the pending request, clearing it.
    pub fn reject(&mut self) {
        if let Some(approval) = self.approval.take() {
            self.log(format!("approval.reject {}", approval.request_id));
        }
        self.omnibar.close();
    }

    pub fn apply_event(&mut self, event: UiEvent) {
        match event {
            UiEvent::OpenTab { uri, area, focus } => {
                self.open_tab(&uri, &area, focus);
            }
            UiEvent::CloseTab(id) => self.close_tab(&id),
            UiEvent::FocusTab(id) => self.focus_tab(&id),
            UiEvent::ToggleArea(area) => self.toggle_area(&area),
            UiEvent::ResourcePatch { uri, patch } => self.apply_resource_patch(&uri, &patch),
            UiEvent::SessionUpdate(update) => self.apply_session_update(&update),
        }
    }

    /// Drive the FSM from one key. Returns whether the key was consumed.
    pub fn handle_key(&mut self, event: &rune::KeyEvent) -> bool {
        use rune::Key;

        if matches!(event.key, Key::Command('k') | Key::Command('p'))
            && self.omnibar.phase == OmniPhase::Closed
        {
            self.omnibar.open(OmniMode::GlobalSearch);
            self.log("omnibar.open global-search");
            return true;
        }

        match self.omnibar.phase {
            OmniPhase::Closed => match &event.key {
                Key::Text(text) if text == "/" || text == ">" => {
                    let mode = if text == ">" {
                        OmniMode::GlobalSearch
                    } else {
                        OmniMode::SlashCommand
                    };
                    self.omnibar.open(mode);
                    self.omnibar.push_str(text);
                    self.omnibar.classify();
                    self.log(format!("omnibar.open {}", self.omnibar.mode.label()));
                    true
                }
                _ => false,
            },
            OmniPhase::Command => match &event.key {
                Key::Escape => {
                    self.omnibar.close();
                    self.log("omnibar.close escape");
                    true
                }
                Key::Enter => {
                    self.submit_command();
                    true
                }
                Key::Backspace => {
                    self.omnibar.backspace();
                    self.omnibar.classify();
                    true
                }
                Key::Text(text) => {
                    self.omnibar.push_str(text);
                    self.omnibar.classify();
                    self.log(format!(
                        "omnibar.input {} mode={}",
                        self.omnibar.input,
                        self.omnibar.mode.label()
                    ));
                    true
                }
                _ => false,
            },
            OmniPhase::Args => match &event.key {
                Key::Escape => {
                    self.omnibar.close();
                    self.log("omnibar.close escape");
                    true
                }
                Key::Enter => {
                    self.omnibar.advance_arg();
                    self.log(format!(
                        "omnibar.args step={} phase={} preview={}",
                        self.omnibar.arg_index,
                        self.omnibar.phase.label(),
                        self.omnibar.preview
                    ));
                    true
                }
                Key::Backspace => {
                    self.omnibar.backspace();
                    self.log(format!("omnibar.args preview={}", self.omnibar.preview));
                    true
                }
                Key::Text(text) => {
                    self.omnibar.push_str(text);
                    self.log(format!("omnibar.args preview={}", self.omnibar.preview));
                    true
                }
                _ => false,
            },
            OmniPhase::Confirm => match &event.key {
                Key::Escape => {
                    self.omnibar.close();
                    self.log("omnibar.close escape");
                    true
                }
                Key::Enter => {
                    self.log(format!("omnibar.confirm {}", self.omnibar.preview));
                    self.dispatch_preview();
                    true
                }
                _ => false,
            },
            OmniPhase::Dispatched => match &event.key {
                Key::Escape => {
                    self.omnibar.close();
                    self.log("omnibar.close escape");
                    true
                }
                _ => false,
            },
            OmniPhase::Approval => match &event.key {
                Key::Text(text) if text.eq_ignore_ascii_case("a") => {
                    self.approve();
                    true
                }
                Key::Enter => {
                    self.approve();
                    true
                }
                Key::Text(text) if text.eq_ignore_ascii_case("r") => {
                    self.reject();
                    true
                }
                Key::Escape => {
                    self.reject();
                    true
                }
                _ => false,
            },
        }
    }
}

fn tile_id(uri: &str) -> String {
    uri.rsplit('/').next().unwrap_or(uri).to_string()
}

fn surface_body(surface: &Value) -> String {
    serde_json::to_string_pretty(surface).unwrap_or_else(|_| surface.to_string())
}
