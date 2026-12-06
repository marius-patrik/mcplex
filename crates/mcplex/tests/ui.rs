#![cfg(feature = "gui")]

use mcplex::ui::omnibar::{OmniMode, OmniPhase};
use mcplex::ui::{UiEvent, UiState, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use serde_json::json;

fn runtime(state: UiState) -> Runtime<UiState> {
    let mut rt = Runtime::new(state, view, (1280.0, 800.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

fn press_state(state: &mut UiState, key: Key) {
    state.handle_key(&KeyEvent { key, mods: Mods::default() });
}

fn click(rt: &mut Runtime<UiState>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing element {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
}

#[test]
fn event_table_routes_every_variant_and_sender_is_usable() {
    let mut state = UiState::default();
    state.apply_event(UiEvent::OpenTab {
        uri: "ui://surface/e1".into(),
        area: "main".into(),
        focus: true,
    });
    let id = state
        .tabs
        .iter()
        .find(|t| t.uri == "ui://surface/e1")
        .unwrap()
        .id
        .clone();
    assert_eq!(state.active["main"], id);

    state.apply_event(UiEvent::FocusTab("tab-0".into()));
    assert_eq!(state.active["main"], "tab-0");

    state.apply_event(UiEvent::ResourcePatch {
        uri: "ui://surface/e1".into(),
        patch: json!({"ops":[{"op":"add","path":"/x","value":1}]}),
    });
    assert_eq!(state.tab(&id).unwrap().surface["x"], 1);

    state.apply_event(UiEvent::SessionUpdate(
        json!({"type":"thought","text":"via event"}),
    ));
    assert!(state.task.lines.iter().any(|l| l == "thought: via event"));

    state.apply_event(UiEvent::ToggleArea("secondary".into()));
    assert!(!state.is_visible("secondary"));

    state.apply_event(UiEvent::CloseTab(id.clone()));
    assert!(state.tab(&id).is_none());

    mcplex::ui::event_sender()
        .send(UiEvent::FocusTab("tab-0".into()))
        .unwrap();
}

#[test]
fn opens_closes_and_focuses_tabs() {
    let mut state = UiState::default();
    let servers = state.active["main"].clone();
    let settings_in_main = state.open_tab("mcplex://settings", "main", true);
    assert_eq!(state.active["main"], settings_in_main);
    assert_eq!(state.tabs.iter().filter(|t| t.uri == "mcplex://settings").count(), 2);

    let again = state.open_tab("mcplex://settings", "main", false);
    assert_eq!(again, settings_in_main, "same uri+area reuses the tab id");
    assert_eq!(state.active["main"], settings_in_main);

    state.focus_tab(&servers);
    assert_eq!(state.active["main"], servers);

    state.close_tab(&settings_in_main);
    assert!(state.tab(&settings_in_main).is_none());
    assert_ne!(state.active.get("main"), Some(&settings_in_main));
}

#[test]
fn toggles_areas_and_rerenders() {
    let mut rt = runtime(UiState::default());
    assert!(rt.find("area.secondary").is_some());
    assert!(rt.find("area.bottom").is_some());

    rt.update(|s, _| s.toggle_area("secondary"));
    rt.frame(0.0);
    assert!(rt.find("area.secondary").is_none());
    assert!(rt.find("area.secondary.collapsed").is_some());

    rt.update(|s, _| s.toggle_area("bottom"));
    rt.frame(0.0);
    assert!(rt.find("area.bottom").is_none());

    rt.update(|s, _| s.toggle_area("secondary"));
    rt.frame(0.0);
    assert!(rt.find("area.secondary").is_some());
}

#[test]
fn resource_patch_updates_surface_and_unknown_opens_error() {
    let mut state = UiState::default();
    let id = state.open_tab("ui://surface/tile-a", "main", true);
    state.apply_resource_patch(
        "ui://surface/tile-a",
        &json!({"ops":[{"op":"add","path":"/title","value":"Patched"}]}),
    );
    let tab = state.tab(&id).unwrap();
    assert_eq!(tab.surface["title"], "Patched");
    assert!(tab.body.contains("Patched"));

    state.apply_resource_patch("ui://surface/missing", &json!({"ops":[]}));
    assert!(state.tabs.iter().any(|t| t.kind == "error"));
    assert_eq!(state.active["main"], state.tabs.last().unwrap().id);
}

#[test]
fn session_updates_refresh_task_and_ignore_unknown_types() {
    let mut state = UiState::default();
    state.apply_session_update(&json!({"type":"thought","text":"looking"}));
    state.apply_session_update(&json!({"type":"plan","nodes":[{"id":"t1","goal":"ship"}]}));
    state.apply_session_update(&json!({"type":"diff","uri":"file:///src/a.rs"}));
    state.apply_session_update(&json!({"type":"tool_call","id":"c1","name":"read_file","status":"ok"}));
    state.apply_session_update(&json!({"type":"failed","error":"boom"}));
    assert_eq!(state.task.status, "failed");
    assert!(state.task.lines.iter().any(|l| l.contains("looking")));
    assert_eq!(state.task.plan, vec!["t1: ship".to_string()]);
    assert_one_task_tab(&state);
    state.apply_session_update(&json!({"type":"something_new","x":1}));
}

fn assert_one_task_tab(state: &UiState) {
    assert_eq!(state.tabs.iter().filter(|t| t.kind == "task").count(), 1);
}

#[test]
fn omnibar_walks_closed_command_args_confirm_dispatch() {
    let mut state = UiState::default();
    press_state(&mut state, Key::Command('k'));
    assert_eq!(state.omnibar.phase, OmniPhase::Command);
    assert_eq!(state.omnibar.mode, OmniMode::GlobalSearch);

    press_state(&mut state, Key::Escape);
    assert_eq!(state.omnibar.phase, OmniPhase::Closed);

    press_state(&mut state, Key::Text("/".into()));
    assert_eq!(state.omnibar.mode, OmniMode::SlashCommand);
    press_state(&mut state, Key::Text("read_file".into()));
    press_state(&mut state, Key::Enter);
    assert_eq!(state.omnibar.phase, OmniPhase::Args);
    assert!(state.omnibar.preview.contains("read_file"));

    press_state(&mut state, Key::Text("/tmp/x".into()));
    assert!(state.omnibar.preview.contains("/tmp/x"));
    press_state(&mut state, Key::Enter);
    assert_eq!(state.omnibar.phase, OmniPhase::Confirm);

    press_state(&mut state, Key::Enter);
    assert_eq!(state.omnibar.phase, OmniPhase::Dispatched);
    assert_eq!(state.last_dispatch.as_ref().unwrap().tool, "read_file");
}

#[test]
fn ask_policy_call_renders_approval_and_approve_dispatches() {
    let mut state = UiState::default();
    state.begin_tool_by_name("write_file");
    press_state(&mut state, Key::Text("/tmp/out.txt".into()));
    press_state(&mut state, Key::Enter);
    press_state(&mut state, Key::Text("hello".into()));
    press_state(&mut state, Key::Enter);
    assert_eq!(state.omnibar.phase, OmniPhase::Confirm);
    press_state(&mut state, Key::Enter);
    assert_eq!(state.omnibar.phase, OmniPhase::Approval);

    let mut rt = runtime(state);
    assert!(rt.find("approval").is_some());
    assert!(rt.find("approval.approve").is_some());
    assert!(rt.find("approval.reject").is_some());
    click(&mut rt, "approval.approve");
    assert!(rt.state.approval.is_none());
    assert_eq!(rt.state.last_dispatch.as_ref().unwrap().tool, "write_file");
}

#[test]
fn input_required_renders_approval_and_reject_clears_it() {
    let mut rt = runtime(UiState::default());
    rt.update(|s, _| {
        s.apply_session_update(&json!({
            "type":"input_required","request_id":"r1","question":"Allow?"
        }))
    });
    rt.frame(0.0);
    assert!(rt.find("approval").is_some());
    click(&mut rt, "approval.reject");
    assert!(rt.state.approval.is_none());
    assert!(rt.find("approval").is_none());
}
