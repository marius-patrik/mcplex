//! Reactive resource-to-tool automation.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::kernel::resources::ResourceEvent;

/// A binding from a resource URI to a tool call template.
#[derive(Debug, Clone, PartialEq)]
pub struct Wire {
    pub id: String,
    pub source_uri: String,
    pub target_tool: String,
    pub arg_template: Value,
}

/// A rendered tool call produced when a watched resource changes.
#[derive(Debug, Clone, PartialEq)]
pub struct WireCall {
    pub wire_id: String,
    pub target_tool: String,
    pub args: Value,
}

/// Holds the active wires and renders target calls from resource patches.
#[derive(Debug, Default)]
pub struct WireEngine {
    wires: Vec<Wire>,
    next_wire: AtomicU64,
    next_pipe: AtomicU64,
}

impl WireEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_wire(
        &mut self,
        source_uri: impl Into<String>,
        target_tool: impl Into<String>,
        arg_template: Value,
    ) -> String {
        let id = format!("wire-{}", self.next_wire.fetch_add(1, Ordering::SeqCst) + 1);
        self.wires.push(Wire {
            id: id.clone(),
            source_uri: source_uri.into(),
            target_tool: target_tool.into(),
            arg_template,
        });
        id
    }

    pub fn pipe_resource(
        &mut self,
        source_uri: impl Into<String>,
        target_tool: impl Into<String>,
        arg_mapping: Value,
    ) -> String {
        let id = format!("pipe-{}", self.next_pipe.fetch_add(1, Ordering::SeqCst) + 1);
        self.wires.push(Wire {
            id: id.clone(),
            source_uri: source_uri.into(),
            target_tool: target_tool.into(),
            arg_template: arg_mapping,
        });
        id
    }

    pub fn wires(&self) -> &[Wire] {
        &self.wires
    }

    /// Render the first wire that watches `event.uri`.
    pub fn on_event(&self, event: &ResourceEvent) -> Option<WireCall> {
        self.wires
            .iter()
            .find(|wire| wire.source_uri == event.uri)
            .map(|wire| WireCall {
                wire_id: wire.id.clone(),
                target_tool: wire.target_tool.clone(),
                args: render_template(&wire.arg_template, &event.value),
            })
    }
}

fn render_template(template: &Value, value: &Value) -> Value {
    match template {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed == "{{value}}" {
                value.clone()
            } else {
                Value::String(text.replace("{{value}}", &value_to_string(value)))
            }
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| render_template(item, value))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), render_template(item, value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(uri: &str, value: Value) -> ResourceEvent {
        ResourceEvent {
            uri: uri.to_string(),
            patch: json!([]),
            value,
        }
    }

    #[test]
    fn renders_exact_value_substitution() {
        let mut engine = WireEngine::new();
        engine.create_wire(
            "mcplex://kv/x",
            "echo",
            json!({"payload": "{{value}}", "label": "n={{value}}"}),
        );

        let call = engine
            .on_event(&event("mcplex://kv/x", json!({"n": 3})))
            .expect("wire should fire");
        assert_eq!(call.target_tool, "echo");
        assert_eq!(
            call.args,
            json!({"payload": {"n": 3}, "label": "n={\"n\":3}"})
        );
    }

    #[test]
    fn ignores_unrelated_resources() {
        let mut engine = WireEngine::new();
        engine.pipe_resource("mcplex://kv/a", "echo", json!({"text": "{{value}}"}));
        assert!(engine.on_event(&event("mcplex://kv/b", json!(1))).is_none());
    }

    #[test]
    fn pipe_resource_uses_arg_mapping() {
        let mut engine = WireEngine::new();
        let id = engine.pipe_resource("mcplex://tab/1", "tool.handle", json!({"tab": "{{value}}"}));
        assert!(id.starts_with("pipe-"));
        let call = engine
            .on_event(&event("mcplex://tab/1", json!({"id": "1"})))
            .unwrap();
        assert_eq!(call.args, json!({"tab": {"id": "1"}}));
    }
}
