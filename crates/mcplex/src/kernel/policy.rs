//! Approval gatekeeper for `elicitation/create` and A2A `input-required`.

use serde_json::Value;

/// Result of evaluating a tool call against the approval policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// The call may run without user interaction.
    Allow,
    /// The call needs an explicit approval before it can run.
    Ask(String),
    /// The call is never allowed.
    Deny(String),
}

/// Default policy for the client self-MCP surface.
#[derive(Debug, Clone, Default)]
pub struct PolicyEngine;

impl PolicyEngine {
    pub fn new() -> Self {
        Self
    }

    /// Classify a tool call. Read-only tools run freely, destructive tools are
    /// denied outright, and a small set of mutations require approval.
    pub fn decide(&self, tool: &str, args: &Value) -> Decision {
        let _ = args;
        let name = tool.to_ascii_lowercase();

        if name.contains("shell") || name.contains("file") || name.contains("delete") {
            return Decision::Deny(format!("{tool} is blocked by the approval policy"));
        }

        if name == "mcplex.server_remove" || name == "mcplex.setting_set" {
            return Decision::Ask(format!("{tool} changes persistent workspace state"));
        }

        if is_read_only(&name) {
            return Decision::Allow;
        }

        Decision::Allow
    }
}

fn is_read_only(name: &str) -> bool {
    ["read", "list", "get", "inspect", "status", "tree", "echo"]
        .iter()
        .any(|needle| name.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_are_allowed() {
        let policy = PolicyEngine::new();
        assert_eq!(
            policy.decide("mcplex.clipboard_read", &json!({})),
            Decision::Allow
        );
        assert_eq!(
            policy.decide("mcplex.inspect_tab_tree", &json!({})),
            Decision::Allow
        );
    }

    #[test]
    fn persistent_mutations_ask() {
        let policy = PolicyEngine::new();
        assert!(matches!(
            policy.decide("mcplex.server_remove", &json!({"id": "x"})),
            Decision::Ask(_)
        ));
        assert!(matches!(
            policy.decide("mcplex.setting_set", &json!({"key": "x", "value": 1})),
            Decision::Ask(_)
        ));
    }

    #[test]
    fn destructive_tools_are_denied() {
        let policy = PolicyEngine::new();
        assert!(matches!(
            policy.decide("shell.exec", &json!({"cmd": "rm -rf /"})),
            Decision::Deny(_)
        ));
        assert!(matches!(
            policy.decide("workspace.file_write", &json!({})),
            Decision::Deny(_)
        ));
        assert!(matches!(
            policy.decide("mcplex.delete_everything", &json!({})),
            Decision::Deny(_)
        ));
    }
}
