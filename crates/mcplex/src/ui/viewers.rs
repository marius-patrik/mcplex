//! Viewer bodies. Every tab renders under a `viewer.<kind>` key; a surface also carries a
//! `surface.<id>` key so resource patches can be asserted structurally.

use rune::ScrollSpec;
use rune::tok::{self, type_};
use rune::{El, col, el, row, text};

use crate::ui::state::{Tab, UiState};

pub fn render(state: &UiState, tab: &Tab, t: &tok::Theme) -> El {
    let accent = tok::accent(0, true);
    let heading = text(tab.title.clone())
        .key("viewer.heading")
        .font(type_::TITLE)
        .color(t.text);
    let body = match tab.kind.as_str() {
        "settings" => settings(tab, t),
        "servers" => servers(state, tab, t, accent),
        "tools" => tools(state, t),
        "task" => task(state, t, accent),
        "surface" => surface(tab, t),
        "error" => error(tab, t),
        "artifact" => artifact(tab, t),
        _ => json(tab, t),
    };
    col()
        .key(format!("viewer.{}", tab.kind))
        .grow(1.0)
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .child(heading)
        .child(body)
}

fn settings(tab: &Tab, t: &tok::Theme) -> El {
    col()
        .key("settings.body")
        .gap(6.0)
        .child(text("Workspace shell").font(type_::BODY).color(t.text))
        .child(text("Headless-first Rune renderer.")
            .font(type_::LABEL)
            .color(t.text_secondary))
        .child(text("The window uses the same tree.")
            .font(type_::LABEL)
            .color(t.text_secondary))
        .child(text(format!("URI: {}", tab.uri))
            .font(type_::MONO_CAPTION)
            .color(t.text_secondary))
}

fn servers(state: &UiState, _tab: &Tab, t: &tok::Theme, accent: rune::Color) -> El {
    let mut list = col().key("servers.list").gap(4.0);
    for server in &state.servers {
        list = list.child(
            row()
                .key(format!("server.{server}"))
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .radius(6.0)
                .fill(t.control_off)
                .child(el().size(8.0, 8.0).radius(4.0).fill(accent))
                .child(text(server.clone()).font(type_::BODY).color(t.text)),
        );
    }
    col()
        .key("servers.body")
        .gap(6.0)
        .child(text(format!("{} servers", state.servers.len()))
            .font(type_::LABEL)
            .color(t.text_secondary))
        .child(list)
}

fn tools(state: &UiState, t: &tok::Theme) -> El {
    let mut list = col().key("tools.list").gap(2.0);
    for tool in &state.tools {
        let suffix = if tool.approval { " · approval" } else { "" };
        list = list.child(
            text(format!("{}{suffix}", tool.name))
                .font(type_::MONO_CAPTION)
                .color(t.text),
        );
    }
    col().key("tools.body").gap(6.0).child(list)
}

fn task(state: &UiState, t: &tok::Theme, accent: rune::Color) -> El {
    let status_color = match state.task.status.as_str() {
        "failed" => tok::accent(2, true),
        "completed" => tok::accent(4, true),
        _ => accent,
    };
    let mut lines = col().key("task.lines").gap(2.0);
    if state.task.lines.is_empty() {
        lines = lines.child(
            text("No session updates yet.")
                .font(type_::LABEL)
                .color(t.text_secondary),
        );
    }
    for line in &state.task.lines {
        lines = lines.child(text(line.clone()).font(type_::MONO_CAPTION).color(t.text));
    }
    if !state.task.plan.is_empty() {
        let mut plan = col().key("task.plan").gap(2.0);
        for node in &state.task.plan {
            plan = plan.child(text(node.clone()).font(type_::LABEL).color(t.text_secondary));
        }
        lines = lines.child(plan);
    }
    col()
        .key("task.body")
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0)
        .child(
            row()
                .key("task.status")
                .gap(6.0)
                .center_y()
                .child(el().size(8.0, 8.0).radius(4.0).fill(status_color))
                .child(text(state.task.status.clone()).font(type_::LABEL).color(t.text)),
        )
        .child(lines.scroll(ScrollSpec::stick_bottom()).shrink().min_h(0.0))
}

fn surface(tab: &Tab, t: &tok::Theme) -> El {
    let id = tab.resource_id.clone().unwrap_or_else(|| "unknown".into());
    let body = text(tab.body.clone())
        .font(type_::MONO_CAPTION)
        .color(t.text);
    el()
        .key(format!("surface.{id}"))
        .grow(1.0)
        .w_full()
        .min_h(0.0)
        .padding(8.0)
        .radius(6.0)
        .fill(t.control_off)
        .child(col().scroll(ScrollSpec::default()).shrink().min_h(0.0).child(body))
}

fn error(tab: &Tab, t: &tok::Theme) -> El {
    el()
        .key("error.body")
        .w_full()
        .padding(10.0)
        .radius(6.0)
        .fill(t.card)
        .border(1.0, tok::accent(2, true))
        .child(text(tab.body.clone()).font(type_::BODY).color(t.text))
}

fn artifact(tab: &Tab, t: &tok::Theme) -> El {
    col()
        .key("artifact.body")
        .gap(4.0)
        .child(text(format!("Artifact {}", tab.resource_id.clone().unwrap_or_default()))
            .font(type_::BODY)
            .color(t.text))
        .child(text(tab.uri.clone()).font(type_::MONO_CAPTION).color(t.text_secondary))
}

fn json(tab: &Tab, t: &tok::Theme) -> El {
    el()
        .key("json.body")
        .w_full()
        .padding(8.0)
        .radius(6.0)
        .fill(t.control_off)
        .child(text(tab.uri.clone()).font(type_::MONO_CAPTION).color(t.text))
}
