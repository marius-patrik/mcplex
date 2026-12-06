//! The four-part chrome: header (omnibar + mode badge), main/secondary/bottom areas, the tool
//! toolbar, the activity dock and the approval gate.

use rune::tok::{self, type_};
use rune::{Color, Cx, El, col, el, row, text};

use crate::ui::omnibar::OmniPhase;
use crate::ui::state::{UiState, AREAS};
use crate::ui::viewers;

pub fn view(state: &UiState, _cx: &mut Cx<UiState>) -> El {
    let t = tok::theme(true);
    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(header(state, &t))
        .child(toolbar(state, &t))
        .child(
            row()
                .key("body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(dock(state, &t))
                .child(area(state, "main", &t).grow(2.0))
                .child(secondary(state, &t)),
        )
        .child(bottom(state, &t))
        .child(status(state, &t));

    if state.approval.is_some() {
        root = root.child(approval(state, &t));
    }
    root
}

fn header(state: &UiState, t: &tok::Theme) -> El {
    let accent = tok::accent(0, true);
    row()
        .key("header")
        .w_full()
        .h(52.0)
        .px(16.0)
        .gap(10.0)
        .center_y()
        .fill(t.card)
        .border(1.0, t.separator)
        .child(text("mcplex").key("brand").font(type_::TITLE).color(t.text))
        .child(omnibar(state, t))
        .child(
            text(state.omnibar.phase.mode_label(state.omnibar.mode))
                .key("omnibar.mode")
                .role("status")
                .label("omnibar mode")
                .font(type_::LABEL)
                .color(accent),
        )
        .child(area_toggle("secondary", state.is_visible("secondary"), t))
        .child(area_toggle("bottom", state.is_visible("bottom"), t))
}

fn omnibar(state: &UiState, t: &tok::Theme) -> El {
    let phase = state.omnibar.phase;
    let empty = state.omnibar.input.is_empty() && phase == OmniPhase::Closed;
    let display = match phase {
        OmniPhase::Args | OmniPhase::Confirm | OmniPhase::Approval => {
            if state.omnibar.preview.is_empty() {
                state.omnibar.last_output.clone()
            } else {
                state.omnibar.preview.clone()
            }
        }
        OmniPhase::Dispatched => {
            if state.omnibar.last_output.is_empty() {
                state.omnibar.input.clone()
            } else {
                state.omnibar.last_output.clone()
            }
        }
        _ if empty => "⌘K search · / commands · > tools".to_string(),
        _ => state.omnibar.input.clone(),
    };
    let hint = empty && phase == OmniPhase::Closed;
    let mut bar = row()
        .key("omnibar")
        .role("searchbox")
        .label("omnibar")
        .grow(1.0)
        .h(30.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(t.control_off)
        .border(1.0, t.separator)
        .child(
            text(display)
                .key("omnibar.input")
                .font(type_::BODY)
                .color(if hint { t.text_secondary } else { t.text }),
        );
    if phase == OmniPhase::Args || phase == OmniPhase::Confirm {
        bar = bar.child(
            text(state.omnibar.preview.clone())
                .key("omnibar.preview")
                .font(type_::MONO_CAPTION)
                .color(t.text_secondary),
        );
    }
    bar
}

fn area_toggle(area: &str, on: bool, t: &tok::Theme) -> El {
    let accent = tok::accent(0, true);
    let key = format!("toggle.{area}");
    let label = area.to_string();
    row()
        .key(key)
        .role("button")
        .label(format!("toggle {area}"))
        .h(24.0)
        .px(8.0)
        .radius(6.0)
        .center_y()
        .fill(if on { accent.alpha(0.22) } else { t.control_off })
        .child(
            text(area.to_string())
                .font(type_::LABEL)
                .color(if on { accent } else { t.text_secondary }),
        )
        .on_press(move |s: &mut UiState| s.toggle_area(&label))
}

fn toolbar(state: &UiState, t: &tok::Theme) -> El {
    let accent = tok::accent(0, true);
    let mut bar = row()
        .key("toolbar")
        .w_full()
        .h(38.0)
        .px(16.0)
        .gap(6.0)
        .center_y()
        .fill(t.bg)
        .border(1.0, t.separator);
    for tool in &state.tools {
        let name = tool.name.clone();
        let key = format!("tool.{name}");
        let suffix = if tool.approval { " ·" } else { "" };
        bar = bar.child(
            row()
                .key(key)
                .role("button")
                .label(name.clone())
                .h(24.0)
                .px(9.0)
                .radius(6.0)
                .center_y()
                .fill(t.control_off)
                .child(
                    text(format!("{name}{suffix}"))
                        .font(type_::LABEL)
                        .color(if tool.approval { accent } else { t.text }),
                )
                .on_press(move |s: &mut UiState| s.begin_tool_by_name(&name)),
        );
    }
    bar
}

fn dock(state: &UiState, t: &tok::Theme) -> El {
    let accent = tok::accent(0, true);
    let mut bar = col()
        .key("dock")
        .w(150.0)
        .h_full()
        .py(10.0)
        .px(8.0)
        .gap(4.0)
        .fill(t.card)
        .border(1.0, t.separator)
        .child(
            text("SERVERS")
                .key("dock.section.servers")
                .font(type_::SECTION)
                .color(t.text_secondary),
        );
    for server in &state.servers {
        let name = server.clone();
        bar = bar.child(
            row()
                .key(format!("dock.server.{name}"))
                .role("button")
                .label(format!("server {name}"))
                .h(24.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(t.control_off)
                .child(el().size(7.0, 7.0).radius(3.5).fill(accent))
                .child(text(name.clone()).font(type_::LABEL).color(t.text)),
        );
    }
    bar = bar.child(
        text("CAPABILITIES")
            .key("dock.section.capabilities")
            .font(type_::SECTION)
            .color(t.text_secondary),
    );
    for (capability, mode) in [("clipboard", "bridged"), ("audio", "client")] {
        bar = bar.child(
            row()
                .key(format!("dock.capability.{capability}"))
                .role("status")
                .label(format!("{capability} {mode}"))
                .h(22.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .child(text(capability.to_string()).font(type_::LABEL).color(t.text))
                .child(text(mode.to_string()).font(type_::LABEL).color(t.text_secondary)),
        );
    }
    bar
}

fn secondary(state: &UiState, t: &tok::Theme) -> El {
    if state.is_visible("secondary") {
        area(state, "secondary", t).w(320.0)
    } else {
        el().key("area.secondary.collapsed").w(0.0).h_full()
    }
}

fn bottom(state: &UiState, t: &tok::Theme) -> El {
    if state.is_visible("bottom") {
        area(state, "bottom", t).h(180.0)
    } else {
        el().key("area.bottom.collapsed").h(0.0)
    }
    .min_h(0.0)
}

fn area(state: &UiState, name: &str, t: &tok::Theme) -> El {
    col()
        .key(format!("area.{name}"))
        .h_full()
        .min_h(0.0)
        .fill(t.bg)
        .border(1.0, t.separator)
        .child(tab_bar(state, name, t))
        .child(active_viewer(state, name, t))
}

fn tab_bar(state: &UiState, area: &str, t: &tok::Theme) -> El {
    let accent = tok::accent(0, true);
    let mut bar = row()
        .key(format!("tabs.{area}"))
        .w_full()
        .h(28.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .fill(t.card);
    for tab in state.tabs.iter().filter(|tab| tab.area == area) {
        let id = tab.id.clone();
        let active = state.active.get(area) == Some(&id);
        let title = tab.title.clone();
        let focus_id = id.clone();
        bar = bar.child(
            row()
                .key(format!("tab.{id}"))
                .role("tab")
                .label(title.clone())
                .h(22.0)
                .px(8.0)
                .radius(5.0)
                .center_y()
                .fill(if active { accent.alpha(0.22) } else { Color::TRANSPARENT })
                .child(
                    text(title)
                        .font(type_::LABEL)
                        .color(if active { accent } else { t.text_secondary }),
                )
                .on_press(move |s: &mut UiState| s.focus_tab(&focus_id)),
        );
        let close_id = id.clone();
        bar = bar.child(
            el()
                .key(format!("tab.close.{id}"))
                .role("button")
                .label("Close tab")
                .size(18.0, 18.0)
                .radius(9.0)
                .center()
                .fill(t.control_off)
                .child(text("×").font(type_::LABEL).color(t.text_secondary))
                .on_press(move |s: &mut UiState| s.close_tab(&close_id)),
        );
    }
    bar
}

fn active_viewer(state: &UiState, area: &str, t: &tok::Theme) -> El {
    match state.active_tab(area) {
        Some(tab) => viewers::render(state, tab, t),
        None => el()
            .key(format!("viewer.empty.{area}"))
            .grow(1.0)
            .w_full()
            .center()
            .child(
                text("No open tab")
                    .font(type_::LABEL)
                    .color(t.text_secondary),
            ),
    }
}

fn status(state: &UiState, t: &tok::Theme) -> El {
    let line = state
        .last_dispatch
        .as_ref()
        .map(|c| format!("last: {}", c.preview))
        .or_else(|| {
            state
                .transcript
                .last()
                .map(|line| format!("log: {line}"))
        })
        .unwrap_or_else(|| "ready".to_string());
    row()
        .key("status")
        .w_full()
        .h(24.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(t.card)
        .border(1.0, t.separator)
        .child(text(line).key("status.line").font(type_::LABEL).color(t.text_secondary))
        .child(
            text(format!("{} tools · {} tabs", state.tools.len(), state.tabs.len()))
                .key("status.counts")
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
}

fn approval(state: &UiState, t: &tok::Theme) -> El {
    let accent = tok::accent(0, true);
    let Some(pending) = &state.approval else {
        return el().key("approval.none").h(0.0);
    };
    row()
        .key("approval")
        .role("alertdialog")
        .label("Approval required")
        .w_full()
        .h(56.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(t.card)
        .border(1.0, accent)
        .child(
            text(pending.question.clone())
                .key("approval.question")
                .font(type_::BODY)
                .color(t.text)
                .grow(1.0),
        )
        .child(
            row()
                .key("approval.approve")
                .role("button")
                .label("Approve")
                .h(26.0)
                .px(12.0)
                .radius(6.0)
                .center_y()
                .fill(accent)
                .child(text("Approve").font(type_::LABEL).color(Color::WHITE))
                .on_press(|s: &mut UiState| s.approve()),
        )
        .child(
            row()
                .key("approval.reject")
                .role("button")
                .label("Reject")
                .h(26.0)
                .px(12.0)
                .radius(6.0)
                .center_y()
                .fill(t.control_off)
                .child(text("Reject").font(type_::LABEL).color(t.text))
                .on_press(|s: &mut UiState| s.reject()),
        )
}

// Keep the area list referenced so the module map and the view agree on the set.
const _AREAS: [&str; 3] = AREAS;
