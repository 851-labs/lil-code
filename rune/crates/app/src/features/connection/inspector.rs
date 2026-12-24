//! The running server's own method list, their schemas and recent calls.

use super::parts;
use crate::{App, app::Outcome, ui};
use lil_rune_core::{
    Api, Failure, Gate,
    protocol::{Describe, Description, Info, methods::API_DESCRIBE},
};
use rune::{Current, El, ScrollSpec, TextEdit, Tx, col, row, spacer, text};
use rune_kit::{Badge, BadgeVariant, Kit, SegmentedControl, TextInput};
use std::time::Duration;

#[derive(Default)]
pub struct Inspector {
    search: TextEdit,
    chosen: Option<String>,
    gate: Gate,
    described: Option<Outcome<Description>>,
    part: usize,
}

#[cfg(test)]
impl Inspector {
    pub fn described(&self) -> bool {
        matches!(self.described, Some(Ok(_)))
    }
}

const PARTS: [&str; 3] = ["Input", "Result", "Example"];

/// Whether this connection may call a method the server listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum May {
    Yes,
    /// Only for the one project or account the token is limited to.
    Limited,
    No,
    /// The server can't report this token's access. Never assume it.
    Unknown,
}

fn may(api: &Api, info: &Info) -> May {
    // The managed owner channel can issue whatever a method needs.
    if api.endpoint().is_some() || info.grant == "discover" {
        return May::Yes;
    }
    match &api.grant {
        None => May::Unknown,
        Some(grant) if !grant.allows(&info.grant) => May::No,
        Some(grant) if grant.unrestricted() => May::Yes,
        Some(_) => May::Limited,
    }
}

fn describe(app: &mut App, name: String) {
    let state = &mut app.features.connection.inspector;
    if state.chosen.as_ref() != Some(&name) {
        state.gate.reset();
        state.described = None;
        state.chosen = Some(name.clone());
    }
    let Some(ticket) = state.gate.begin() else {
        return;
    };
    let input = Describe { method: name };
    app.load(API_DESCRIBE, input, None, move |app, result| {
        let state = &mut app.features.connection.inspector;
        if state.gate.finish(ticket).is_some() {
            state.described = Some(result);
        }
    });
}

pub fn methods(app: &App, api: &Api, k: &Kit) -> El {
    let state = &app.features.connection.inspector;
    let live = app.features.connection.server.methods.as_ref();
    let catalog = &live.unwrap_or(&api.catalog).methods;
    let query = state.search.text.trim().to_lowercase();
    let found: Vec<_> = catalog
        .iter()
        .filter(|info| {
            [&info.name, &info.summary, &info.grant]
                .iter()
                .any(|words| words.to_lowercase().contains(&query))
        })
        .collect();
    let mut search = TextInput::new(&state.search)
        .label("Search methods")
        .placeholder("Search by name, purpose or permission")
        .width(None)
        .spellcheck(false)
        .leading_icon(k.glyph.search)
        .on_edit(|app: &mut App| &mut app.features.connection.inspector.search);
    if !state.search.text.is_empty() {
        search = search
            .clear_button()
            .clear_button_label("Clear search")
            .on_action(|app: &mut App, _| app.features.connection.inspector.search.clear());
    }
    let search = search.build(k).key("method-search");
    let count = if query.is_empty() {
        format!("{} methods", catalog.len())
    } else {
        format!("{} of {} methods", found.len(), catalog.len())
    };
    let mut list = col().w_full().role("list").label("Methods".to_owned());
    for info in &found {
        list = list.child(method(api, info, state.chosen.as_ref(), k));
    }
    if found.is_empty() {
        list = list.child(ui::empty(
            k,
            "No matching methods",
            "Try part of a name, such as thread.",
        ));
    }
    let mut page = col()
        .key("methods")
        .w_full()
        .gap(16.0)
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(search)
                .child(ui::note(k, &count).role("status")),
        )
        .child(
            col()
                .key("method-list")
                .w_full()
                // Leave room for the schema once a method is chosen.
                .max_h(if state.chosen.is_some() { 296.0 } else { 540.0 })
                .radius(k.radius.md)
                .border(1.0, k.c.border_weak)
                .fill(k.c.layer_01)
                .child(
                    col()
                        .key("method-scroll")
                        .w_full()
                        .shrink()
                        .min_h(0.0)
                        .scroll(ScrollSpec::default())
                        .child(list),
                ),
        );
    if let Some(name) = &state.chosen {
        let info = catalog.iter().find(|info| info.name == *name);
        page = page.child(detail(api, state, name, info, k));
    }
    page
}

fn permission(api: &Api, info: &Info) -> (&'static str, BadgeVariant) {
    match may(api, info) {
        May::Yes => ("Allowed", BadgeVariant::Success),
        May::Limited => ("Within limits", BadgeVariant::Accent),
        May::No => ("Not allowed", BadgeVariant::Neutral),
        May::Unknown => ("Unknown", BadgeVariant::Warning),
    }
}

fn badge(k: &Kit, words: &str, variant: BadgeVariant) -> El {
    Badge::new(words.to_owned())
        .variant(variant)
        .non_live()
        .build(k)
        .a11y_hidden()
}

fn method(api: &Api, info: &Info, chosen: Option<&String>, k: &Kit) -> El {
    let (words, variant) = permission(api, info);
    let effect = if info.mutation { "Changes" } else { "Reads" };
    let name = info.name.clone();
    let selected = chosen == Some(&info.name);
    let mut line = row()
        .key(format!("method-{name}"))
        .role("button")
        .focusable(true)
        .label(name.clone())
        .description(format!(
            "{}. {effect}. Needs {}. {words}.",
            info.summary, info.grant
        ))
        .w_full()
        .gap(8.0)
        .px(12.0)
        .py(8.0)
        .center_y()
        .hover_fill(k.c.hover)
        .focus_ring(2.0, -2.0, k.c.border_focus)
        .on_press({
            let name = name.clone();
            move |app: &mut App| describe(app, name.clone())
        })
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(name)
                        .font(k.ty.mono)
                        .color(k.c.text_base)
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(info.summary.clone())
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .w_full()
                        .truncate()
                        .a11y_hidden(),
                ),
        );
    if info.mutation {
        line = line.child(badge(k, "Changes", BadgeVariant::Neutral));
    }
    line = line
        .child(badge(k, &info.grant, BadgeVariant::Neutral))
        .child(badge(k, words, variant));
    if selected {
        line = line.fill(k.c.pressed).current(Current::True);
    }
    line
}

fn detail(api: &Api, state: &Inspector, name: &str, info: Option<&Info>, k: &Kit) -> El {
    let mut card = ui::card(k).key("method-detail").child(
        text(name.to_owned())
            .font(k.ty.mono)
            .color(k.c.text_base)
            .w_full()
            .truncate(),
    );
    if let Some(info) = info {
        let (words, _) = permission(api, info);
        let (label, _) = parts::scope(&info.grant);
        let effect = if info.mutation {
            "Changes something, so each request needs its own ID."
        } else {
            "Only reads."
        };
        card = card.child(ui::note(
            k,
            &format!("{}. {effect} Needs {label}. {words}.", info.summary),
        ));
    }
    let described = match &state.described {
        None => return card.child(ui::loading(k, "Loading schema")),
        Some(Err(failure)) => return card.child(ui::failure(k, failure)),
        Some(Ok(described)) => described,
    };
    let value = match state.part {
        0 => &described.input_schema,
        1 => &described.result_schema,
        _ => &described.example,
    };
    let json = serde_json::to_string_pretty(value).unwrap_or_default();
    let tabs = SegmentedControl::new(&PARTS, Some(state.part))
        .label("Schema")
        .fit()
        .on_pick(|app: &mut App, index: usize, _: &mut Tx| {
            app.features.connection.inspector.part = index;
        })
        .build(k)
        .key("schema-tabs");
    card.child(row().w_full().child(tabs)).child(
        col()
            .key(format!("schema-{name}-{}", state.part))
            .w_full()
            .max_h(320.0)
            .radius(k.radius.sm)
            .fill(k.c.bg_base)
            .border(1.0, k.c.border_muted)
            .child(
                col()
                    .key("schema-scroll")
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .scroll_xy()
                    .child(
                        text(json)
                            .key("schema-text")
                            .font(k.ty.mono)
                            .color(k.c.text_base)
                            .selectable(true)
                            .px(12.0)
                            .py(10.0),
                    ),
            ),
    )
}

/// How a call ended, without repeating anything the server said.
fn result(failure: Option<&Failure>) -> String {
    match failure {
        None => "OK".into(),
        Some(Failure::Rejected { status, code, .. }) => format!("{status} {code}"),
        Some(Failure::Offline) => "Not sent".into(),
        Some(Failure::Unconfirmed) => "Not confirmed".into(),
        Some(Failure::Unreadable) => "Unreadable reply".into(),
        Some(Failure::NotPermitted(_)) => "Not permitted".into(),
        Some(Failure::Missing(_)) => "Not offered".into(),
        Some(Failure::Unsupported(_)) => "Wrong version".into(),
        Some(Failure::Service(_)) => "Server problem".into(),
        Some(Failure::Invalid(_) | Failure::Superseded) => "Not sent".into(),
    }
}

fn took(time: Duration) -> String {
    match time.as_millis() {
        0 => "<1 ms".into(),
        ms @ 1..1000 => format!("{ms} ms"),
        ms => format!("{:.1} s", ms as f64 / 1000.0),
    }
}

pub fn activity(api: &Api, k: &Kit) -> El {
    let calls = api.log();
    let mut list = col().w_full().role("list").label("Recent calls".to_owned());
    for (index, call) in calls.iter().rev().take(200).enumerate() {
        let (words, took) = (result(call.failure.as_ref()), took(call.took));
        let color = if call.failure.is_some() {
            k.c.danger.fg
        } else {
            k.c.text_muted
        };
        list = list.child(
            row()
                .key(format!("call-{}", calls.len() - index))
                .role("listitem")
                .label(format!("{}, {words}, {took}", call.method))
                .w_full()
                .gap(12.0)
                .px(12.0)
                .py(7.0)
                .center_y()
                .child(
                    text(call.method.clone())
                        .font(k.ty.mono)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(text(words).font(k.ty.ui).color(color))
                .child(
                    row()
                        .w(72.0)
                        .child(spacer())
                        .child(text(took).font(k.ty.ui).color(k.c.text_muted)),
                ),
        );
    }
    col()
        .key("activity")
        .w_full()
        .gap(12.0)
        .child(ui::note(
            k,
            "Recent calls from this connection, newest first. The app keeps only the method, time and result, never what was sent or returned.",
        ))
        .child(
            col()
                .key("activity-list")
                .w_full()
                .max_h(480.0)
                .radius(k.radius.md)
                .border(1.0, k.c.border_weak)
                .fill(k.c.layer_01)
                .child(
                    col()
                        .key("activity-scroll")
                        .w_full()
                        .shrink()
                        .min_h(0.0)
                        .scroll(ScrollSpec::default())
                        .child(list),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_call_shows_its_code_and_never_the_servers_words() {
        let failure = Failure::Rejected {
            status: 409,
            code: "stale_turn".into(),
            message: "private words".into(),
        };
        assert_eq!(result(Some(&failure)), "409 stale_turn");
        assert_eq!(took(Duration::from_millis(1500)), "1.5 s");
    }
}
