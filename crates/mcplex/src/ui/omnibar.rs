//! Omnibar five-mode FSM (`docs/UI-HEADLESS.md` §4), plus the concrete closed → command →
//! args → confirm → dispatched pipeline the acceptance drives.
//!
//! The documented modes are `TabBound`, `AgentPrompt`, `SlashCommand`, `GlobalSearch` and
//! `ToolArgStepper`/`ApprovalGate`. The pipeline phases are an implementation detail: a closed
//! overlay opens into `Command` (classified into one of the input modes), a selected tool moves
//! to `Args`, then `Confirm`, then `Dispatched`. Approval-required calls park in `Approval`
//! until the user approves or rejects.

use serde_json::Value;

/// What the overlay is doing right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OmniPhase {
    /// No overlay: the focused tab is bound to its own `ui/omnibarTool`, if any.
    #[default]
    Closed,
    /// Editing the query; [`OmniMode`] says which of the documented modes it is.
    Command,
    /// Stepping the selected tool's `inputSchema` properties.
    Args,
    /// Previewing the fully filled call.
    Confirm,
    /// The call was dispatched (or the prompt was recorded).
    Dispatched,
    /// An `input_required` / Ask-policy call is waiting for Approve/Reject.
    Approval,
}

impl OmniPhase {
    pub fn label(self) -> &'static str {
        match self {
            OmniPhase::Closed => "tab",
            OmniPhase::Command => "command",
            OmniPhase::Args => "args",
            OmniPhase::Confirm => "confirm",
            OmniPhase::Dispatched => "dispatched",
            OmniPhase::Approval => "approval",
        }
    }

    /// The five documented modes, as the badge shows them.
    pub fn mode_label(self, mode: OmniMode) -> &'static str {
        match self {
            OmniPhase::Closed => "tab-bound",
            OmniPhase::Args | OmniPhase::Confirm => "tool-arg-stepper",
            OmniPhase::Approval => "approval-gate",
            OmniPhase::Dispatched => "dispatched",
            OmniPhase::Command => mode.label(),
        }
    }
}

/// The documented omnibar modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OmniMode {
    #[default]
    TabBound,
    AgentPrompt,
    SlashCommand,
    GlobalSearch,
    ToolArgStepper,
    ApprovalGate,
}

impl OmniMode {
    pub fn label(self) -> &'static str {
        match self {
            OmniMode::TabBound => "tab-bound",
            OmniMode::AgentPrompt => "agent-prompt",
            OmniMode::SlashCommand => "slash-command",
            OmniMode::GlobalSearch => "global-search",
            OmniMode::ToolArgStepper => "tool-arg-stepper",
            OmniMode::ApprovalGate => "approval-gate",
        }
    }
}

/// One `inputSchema` property being stepped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArgStep {
    pub name: String,
    pub value: String,
}

/// The omnibar's editable state.
#[derive(Clone, Debug)]
pub struct Omnibar {
    pub phase: OmniPhase,
    pub mode: OmniMode,
    pub input: String,
    pub tool: Option<String>,
    pub args: Vec<ArgStep>,
    pub arg_index: usize,
    pub preview: String,
    pub last_output: String,
}

impl Default for Omnibar {
    fn default() -> Self {
        Omnibar {
            phase: OmniPhase::Closed,
            mode: OmniMode::TabBound,
            input: String::new(),
            tool: None,
            args: Vec::new(),
            arg_index: 0,
            preview: String::new(),
            last_output: String::new(),
        }
    }
}

impl Omnibar {
    pub fn is_open(&self) -> bool {
        self.phase != OmniPhase::Closed
    }

    /// Open the overlay in `mode`, clearing any previous query.
    pub fn open(&mut self, mode: OmniMode) {
        self.phase = OmniPhase::Command;
        self.mode = mode;
        self.input.clear();
        self.tool = None;
        self.args.clear();
        self.arg_index = 0;
        self.preview.clear();
        self.last_output.clear();
    }

    pub fn close(&mut self) {
        self.phase = OmniPhase::Closed;
        self.mode = OmniMode::TabBound;
        self.input.clear();
        self.tool = None;
        self.args.clear();
        self.arg_index = 0;
        self.preview.clear();
    }

    pub fn push_str(&mut self, text: &str) {
        self.input.push_str(text);
        if self.phase == OmniPhase::Args {
            if let Some(arg) = self.args.get_mut(self.arg_index) {
                arg.value.push_str(text);
            }
            self.refresh_preview();
        }
    }

    pub fn push_char(&mut self, c: char) {
        let mut buf = [0u8; 4];
        self.push_str(c.encode_utf8(&mut buf));
    }

    pub fn backspace(&mut self) {
        if self.phase == OmniPhase::Args {
            if let Some(arg) = self.args.get_mut(self.arg_index) {
                arg.value.pop();
            }
            self.refresh_preview();
        }
        self.input.pop();
    }

    /// Re-derive the documented mode from the query prefix while editing a command.
    pub fn classify(&mut self) {
        if self.phase != OmniPhase::Command {
            return;
        }
        self.mode = if self.input.starts_with('/') {
            OmniMode::SlashCommand
        } else if self.input.starts_with('>') {
            OmniMode::GlobalSearch
        } else if self.input.is_empty() {
            OmniMode::TabBound
        } else {
            OmniMode::AgentPrompt
        };
    }

    /// Begin stepping `tool`'s properties, given their names (already ordered).
    pub fn begin_tool(&mut self, tool: &str, property_names: Vec<String>) {
        self.phase = if property_names.is_empty() {
            OmniPhase::Confirm
        } else {
            OmniPhase::Args
        };
        self.mode = OmniMode::ToolArgStepper;
        self.tool = Some(tool.to_string());
        self.args = property_names
            .into_iter()
            .map(|name| ArgStep { name, value: String::new() })
            .collect();
        self.arg_index = 0;
        self.input.clear();
        self.refresh_preview();
    }

    /// Enter on the args step: advance to the next property, or move to confirm.
    pub fn advance_arg(&mut self) {
        if self.phase != OmniPhase::Args {
            return;
        }
        if self.arg_index + 1 < self.args.len() {
            self.arg_index += 1;
        } else {
            self.phase = OmniPhase::Confirm;
        }
        self.refresh_preview();
    }

    pub fn refresh_preview(&mut self) {
        let tool = self.tool.clone().unwrap_or_default();
        let args = self
            .args
            .iter()
            .map(|a| {
                let value = shell_quote(&a.value);
                format!("{}={value}", a.name)
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.preview = if args.is_empty() {
            format!("{tool}()")
        } else {
            format!("{tool}({args})")
        };
    }

    /// The args as a JSON object for dispatch.
    pub fn args_json(&self) -> Value {
        let mut map = serde_json::Map::new();
        for arg in &self.args {
            map.insert(arg.name.clone(), Value::String(arg.value.clone()));
        }
        Value::Object(map)
    }
}

fn shell_quote(value: &str) -> String {
    if value.chars().all(|c| c.is_alphanumeric() || "/._-".contains(c)) {
        value.to_string()
    } else {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_maps_prefixes_to_documented_modes() {
        let mut o = Omnibar::default();
        o.open(OmniMode::TabBound);
        o.push_str("/");
        o.classify();
        assert_eq!(o.mode, OmniMode::SlashCommand);
        o.input.clear();
        o.push_str(">");
        o.classify();
        assert_eq!(o.mode, OmniMode::GlobalSearch);
        o.input.clear();
        o.push_str("hello");
        o.classify();
        assert_eq!(o.mode, OmniMode::AgentPrompt);
    }

    #[test]
    fn steps_args_and_previews_the_call() {
        let mut o = Omnibar::default();
        o.begin_tool("read_file", vec!["path".into()]);
        assert_eq!(o.phase, OmniPhase::Args);
        o.push_str("/tmp/x");
        assert_eq!(o.preview, "read_file(path=/tmp/x)");
        o.advance_arg();
        assert_eq!(o.phase, OmniPhase::Confirm);
    }
}
