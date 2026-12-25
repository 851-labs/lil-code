//! The left column: where to go, search, and every conversation in order.

use super::{
    actions::{self, Dragged, EDITOR, Mark, Subject},
    flip, load,
    menu::{self, Target},
    order::{Group, Row},
};
use crate::{
    App, Route, Section,
    app::now_ms,
    ui::{self, visible},
};
use lil_rune_core::{
    model::{Activity, Open, Thread},
    protocol::Status,
};
use rune::{
    Cx, DragPayload, El, GrowthSpec, Icon, Key, KeyEvent, PayloadHover, PointerEvent, ScrollSpec,
    Tx, col, el, row, text,
};
use rune_kit::{
    ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Spinner, TextInput, glyphs,
    shell::{SidebarHeader, SidebarRow},
};
use std::borrow::Cow;

const ROW: f32 = 44.0;
const HEADING: f32 = 34.0;

static COMPOSE: Icon = Icon {
    name: "lil-compose",
    view: 16.0,
    body: r#"<path d="M13.5 8.5V13.5H2.5V2.5H7.5M6.5 9.5V7.5L11.5 2.5L13.5 4.5L8.5 9.5H6.5Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};
static SETTINGS: Icon = Icon {
    name: "lil-settings",
    view: 16.0,
    body: r#"<path d="M2 5H8M12 5H14M2 11H4M8 11H14M12 5A2 2 0 1 1 8 5A2 2 0 1 1 12 5ZM8 11A2 2 0 1 1 4 11A2 2 0 1 1 8 11Z" stroke="currentColor" stroke-linecap="round"/>"#,
};
static ORGANIZE: Icon = Icon {
    name: "lil-organize",
    view: 16.0,
    body: r#"<path d="M2.5 4.5H13.5M4.5 8H11.5M6.5 11.5H9.5" stroke="currentColor" stroke-linecap="round"/>"#,
};
static MORE: Icon = Icon {
    name: "lil-more",
    view: 16.0,
    body: r#"<path d="M4 8H4.01M8 8H8.01M12 8H12.01" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
};

pub fn view(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let state = &app.features.sidebar;
    let mut top = col()
        .key("sidebar-top")
        .w_full()
        .gap(2.0)
        .child(link(
            k,
            "sidebar-new",
            &COMPOSE,
            "New conversation",
            app.route == Route::New,
            Route::New,
        ))
        .child(link(
            k,
            "sidebar-settings",
            &SETTINGS,
            "Settings",
            matches!(app.route, Route::Settings(_)),
            Route::Settings(Section::General),
        ))
        .child(search(app, k, layer));
    if let Some(edit) = &state.edit {
        if matches!(edit.subject, Subject::NewSection(_)) {
            top = top.child(
                row()
                    .key("new-section")
                    .w_full()
                    .pt(6.0)
                    .child(editor(app, k)),
            );
            if actions::blocked(app) {
                top = top.child(row().key("new-section-blocked").w_full().px(8.0).pt(6.0).child(ui::note(
                    k,
                    "An earlier request may already have made this section. Look for it below and settle the notice at the top before making another.",
                )));
            }
        }
        if let Some(failure) = &edit.failure {
            top = top.child(
                col()
                    .key("edit-problem")
                    .w_full()
                    .pt(6.0)
                    .child(ui::failure(k, failure)),
            );
        }
    }
    if let Some(problem) = &state.problem {
        top = top.child(
            col()
                .key("sidebar-problem")
                .w_full()
                .pt(6.0)
                .gap(4.0)
                .child(ui::failure(k, problem))
                .child(ui::button(
                    k,
                    "sidebar-dismiss",
                    "Dismiss",
                    ButtonVariant::Ghost,
                    true,
                    |app, _| {
                        app.features.sidebar.problem = None;
                        app.focus = Some("sidebar-new".into());
                    },
                )),
        );
    }
    top = top.children(notes(app, k));
    if !state.rows.is_empty() {
        // Keep “5m” honest while nothing else happens.
        let now = now_ms();
        cx.wake_at_unix((now - now % 60_000 + 60_000) as i64);
    }
    col()
        .key("sidebar")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .child(top)
        .child(body(app, k).w_full().grow(1.0).shrink().min_h(0.0))
        .child(menu::view(app, k, layer))
}

fn link(k: &Kit, key: &str, icon: &'static Icon, label: &str, selected: bool, route: Route) -> El {
    SidebarRow::new(label)
        .icon(icon)
        .selected(selected)
        .on_select(move |app: &mut App, tx: &mut Tx| {
            if route == Route::New {
                tx.focus_when_shown("composer-text", false);
            }
            // Settings opens where it was left.
            let inside = matches!(
                (&app.route, &route),
                (Route::Settings(_), Route::Settings(_))
            );
            if !inside {
                app.go(route.clone());
            }
        })
        .build(k)
        .key(key.to_owned())
        .role("button")
}

fn search(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut field = TextInput::new(&app.features.sidebar.search)
        .label("Search conversations")
        .placeholder("Search")
        .leading_icon(&glyphs::SEARCH)
        .leading_icon_size(14.0)
        .width(None)
        .on_edit(|app: &mut App| &mut app.features.sidebar.search)
        .on_change(|app: &mut App, _: &mut Tx| actions::searched(app))
        .on_key(|app: &mut App, key: &KeyEvent, tx: &mut Tx| match key.key {
            Key::Escape if !app.features.sidebar.search.text.is_empty() => {
                actions::clear_search(app);
                true
            }
            Key::Down | Key::Enter => {
                let Some(id) = first(app) else { return false };
                if key.key == Key::Enter {
                    app.open_thread(id);
                } else {
                    tx.focus_when_shown(id, true);
                }
                true
            }
            _ => false,
        });
    if !app.features.sidebar.search.text.is_empty() {
        field = field.trailing(
            IconButton::new(&glyphs::CLOSE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .side(24.0)
                .label("Clear search")
                .on_press(|app: &mut App, tx: &mut Tx| {
                    actions::clear_search(app);
                    tx.focus("sidebar-search", false);
                })
                .build(k)
                .key("sidebar-clear"),
        );
    }
    let field = field.build(k).key("sidebar-search");
    let mut bar = row()
        .w_full()
        .pt(6.0)
        .gap(4.0)
        .center_y()
        .child(field.grow(1.0).shrink().min_w(0.0));
    if menu::list_has_actions(app) {
        let button = ui::icon_button(
            k,
            "sidebar-organize",
            &ORGANIZE,
            "Organize conversations",
            |app, tx| menu::open_here(app, Target::List, tx),
        );
        bar = bar.child(menu::organize(app, k, button, layer));
    }
    bar
}

/// The first conversation in the list as drawn.
fn first(app: &App) -> Option<String> {
    listed(app).next().map(str::to_owned)
}

/// The conversations on show, from the top. Closed groups are left out.
pub fn listed(app: &App) -> impl Iterator<Item = &str> {
    app.features
        .sidebar
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Thread { id, .. } => Some(id.as_str()),
            Row::Heading { .. } => None,
        })
}

/// What couldn't be read or shown. Hiding it would look like data loss.
fn notes(app: &App, k: &Kit) -> Vec<El> {
    let loads = &app.features.sidebar.loads;
    let mut notes = vec![];
    let mut say = |key: &str, words: String| {
        notes.push(
            text(words)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w_full()
                .wrap_anywhere()
                .key(key.to_owned())
                .role("status")
                .px(8.0)
                .pt(6.0),
        );
    };
    match loads.unreadable {
        0 => {}
        1 => say(
            "unreadable-threads",
            "1 conversation can’t be shown by this build.".into(),
        ),
        n => say(
            "unreadable-threads",
            format!("{n} conversations can’t be shown by this build."),
        ),
    }
    if loads.unreadable_sections > 0 {
        say(
            "unreadable-sections",
            "Some sections can’t be shown by this build. Their conversations are listed below."
                .into(),
        );
    }
    if let Some(name) = &loads.grouping {
        say(
            "unknown-grouping",
            format!(
                "This build doesn’t know the grouping “{}”, so the list isn’t grouped.",
                visible(name)
            ),
        );
    }
    // Until there's a list, `body` says what went wrong.
    let stale = loads.failure.as_ref().or(loads.sidebar_failure.as_ref());
    if let Some(failure) = stale.filter(|failure| loads.ready && !app.bannered(failure)) {
        say(
            "stale-list",
            format!("The list may be out of date. {failure}"),
        );
        notes.push(ui::button(
            k,
            "sidebar-retry",
            "Try again",
            ButtonVariant::Ghost,
            true,
            |app, _| {
                app.pass("sidebar-retry", "sidebar-new");
                load::reload(app);
            },
        ));
    }
    notes
}

fn body(app: &App, k: &Kit) -> El {
    let state = &app.features.sidebar;
    if !state.loads.ready {
        return match &state.loads.failure {
            Some(failure) => col()
                .gap(8.0)
                .child(ui::failure(k, failure))
                .child(ui::button(
                    k,
                    "sidebar-retry",
                    "Try again",
                    ButtonVariant::Neutral,
                    true,
                    |app, _| {
                        app.pass("sidebar-retry", "sidebar-new");
                        load::reload(app);
                    },
                )),
            None => ui::loading(k, "Loading conversations"),
        };
    }
    if state.rows.is_empty() {
        let (title, detail) = if state.search.text.trim().is_empty() {
            ("No conversations yet", "New ones appear here.")
        } else {
            ("No matches", "Search looks at titles and projects.")
        };
        return ui::empty(k, title, detail).role("status").label(title);
    }
    let (kit, open) = (k.clone(), app.thread_id());
    let list = col()
        .key("sidebar-list")
        .role("list")
        .label("Conversations")
        .focus_group()
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            state.rows.len(),
            ROW,
            |app: &App, index| {
                let row = app.features.sidebar.rows.get(index);
                Cow::Borrowed(row.map_or("", Row::key))
            },
            move |app: &App, index| match app.features.sidebar.rows.get(index) {
                Some(Row::Heading {
                    key,
                    group,
                    title,
                    count,
                    closed,
                }) => heading(app, &kit, key, group, title, *count, *closed),
                Some(Row::Thread {
                    id,
                    index,
                    group,
                    subtitle,
                    twin,
                }) => {
                    // The list and its rows are replaced together, but never
                    // draw one conversation under another's name.
                    let thread = app.shared.threads.get(*index);
                    match thread.filter(|t| t.thread_id == *id) {
                        Some(thread) => conversation(app, &kit, thread, group, subtitle, *twin),
                        None => el().h(ROW),
                    }
                }
                None => el().h(ROW),
            },
        )
        .virtual_row_heights(
            |app: &App, index| match app.features.sidebar.rows.get(index) {
                Some(Row::Heading { .. }) => HEADING,
                _ => ROW,
            },
        )
        .virtual_rows_version(state.version)
        .virtual_row_labels(|app: &App, index| {
            let state = &app.features.sidebar;
            match state.rows.get(index) {
                Some(Row::Heading { title, .. }) => Cow::Borrowed(title.as_str()),
                Some(Row::Thread { index, .. }) => {
                    let thread = app.shared.threads.get(*index);
                    thread.map_or("".into(), |t| visible(&t.title).into())
                }
                None => "".into(),
            }
        })
        .reveal_selected(true)
        .virtual_selected_row(open);
    col()
        .key("sidebar-scroll")
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
}

fn conversation(
    app: &App,
    k: &Kit,
    thread: &Thread,
    group: &Group,
    place: &str,
    twin: Option<(usize, usize)>,
) -> El {
    let id = thread.thread_id.clone();
    let state = &app.features.sidebar;
    let editing = state
        .edit
        .as_ref()
        .is_some_and(|edit| edit.subject == Subject::Thread(id.clone()));
    if editing {
        return row()
            .key(id)
            .w_full()
            .h(ROW)
            .center_y()
            .child(editor(app, k));
    }

    let (words, color) = ui::status(k, &thread.status);
    let done = thread.status == Open::Known(Status::Completed);
    let subtitle = match (done, place.is_empty()) {
        (true, false) => place.to_owned(),
        (_, true) => words,
        (false, false) => format!("{words} · {place}"),
    };
    let ago = ui::ago(thread.updated_at, now_ms());
    let title = visible(&thread.title);
    let name = twin
        .map(|(place, total)| format!("{title}, {subtitle}, {place} of {total} with this title"));
    let actions = menu::has_actions(app, thread);
    let selected = app.thread_id() == Some(id.as_str());
    let mut line = SidebarRow::new(title.clone())
        .height(ROW)
        .subtitle(subtitle)
        .selected(selected)
        .trailing(trail(k, thread, group, &ago, actions, selected));
    if thread.status == Open::Known(Status::Waiting) {
        line = line.subtitle_color(color);
    }
    let open = id.clone();
    let mut line = line
        .on_select(move |app: &mut App, _| app.open_thread(open.clone()))
        .build(k)
        .key(id.clone())
        .focus_ring(2.0, -2.0, k.c.border_focus)
        .description(if ago == "now" {
            "Updated just now".to_owned()
        } else {
            format!("Updated {ago} ago")
        });
    if let Some(name) = name {
        line = line.label(name);
    }
    if actions {
        let target = Target::Thread(id.clone(), group.clone());
        let rename = id.clone();
        line = line
            .on_secondary_press(move |app: &mut App, at, _| menu::open(app, target.clone(), at))
            .on_key(move |app: &mut App, key: &KeyEvent, tx: &mut Tx| {
                let wanted = key.key == Key::Function(2);
                if wanted {
                    actions::edit(app, Subject::Thread(rename.clone()), tx);
                }
                wanted
            });
    }
    if can_drag(app) && !thread.archived {
        line = line
            .drag_payload(Dragged::Thread(id.clone()))
            .drag_preview_label(title);
    }
    droppable(app, k, line, &id, group, Some(id.clone()), ROW)
}

/// The time, which gives way to the menu button under the pointer, and a mark
/// for anything that isn't finished.
fn trail(k: &Kit, thread: &Thread, group: &Group, ago: &str, actions: bool, selected: bool) -> El {
    let dot = |color| el().size(7.0, 7.0).radius(3.5).fill(color);
    let mark = match (&thread.status, thread.status.activity()) {
        (Open::Known(Status::Waiting), _) => Some(dot(k.c.bg_accent)),
        (_, Activity::Active) => Some(Spinner::new().size(12.0).color(k.c.icon_muted).build(k)),
        // Unknown is neither busy nor finished.
        (_, Activity::Unknown) => Some(text("?").font(k.ty.small_medium).color(k.c.text_muted)),
        (Open::Known(Status::Failed), _) => Some(dot(k.c.danger.icon)),
        _ => None,
    };
    let time = text(ago.to_owned()).font(k.ty.small).color(k.c.text_muted);
    let mut end = row()
        .key("trail")
        .h(24.0)
        .w(44.0)
        .gap(6.0)
        .center_y()
        .justify_end()
        .children(mark.map(|mark| row().key("mark").child(mark).a11y_hidden()));
    let shown = row().key("time").child(time).a11y_hidden();
    if !actions {
        return end.child(shown);
    }
    let target = Target::Thread(thread.thread_id.clone(), group.clone());
    // The open conversation always shows its button, and Tab reaches it. Macs
    // have no menu key.
    if selected {
        let label = format!("Actions for {}", visible(&thread.title));
        return end.child(more(k, &label, target).focusable(true));
    }
    end = end.child(shown.group_opacity(1.0, 0.0)).child(
        more(
            k,
            &format!("Actions for {}", visible(&thread.title)),
            target,
        )
        // The row draws its own.
        .no_focus_ring()
        .absolute(20.0, 0.0)
        .group_opacity(0.0, 1.0),
    );
    end
}

/// Pointer only, unless its row is open. The menu key and a secondary press open the same menu, and
/// the arrow keys step through rows without stopping here.
fn more(k: &Kit, label: &str, target: Target) -> El {
    IconButton::new(&MORE)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .side(24.0)
        .label(label.to_owned())
        .on_press(move |app: &mut App, tx: &mut Tx| menu::open_here(app, target.clone(), tx))
        .build(k)
        .key("more")
        .focusable(false)
}

fn heading(
    app: &App,
    k: &Kit,
    key: &str,
    group: &Group,
    title: &str,
    count: usize,
    closed: Option<bool>,
) -> El {
    if let (Some(edit), Group::Section(id)) = (&app.features.sidebar.edit, group)
        && edit.subject == Subject::Section(id.clone())
    {
        return row()
            .key(key.to_owned())
            .w_full()
            .h(HEADING)
            .center_y()
            .child(editor(app, k));
    }
    let mut line = SidebarHeader::new(title);
    // Open groups show their rows. A closed one says how many it hides.
    if closed == Some(true) {
        line = line.count(count);
    }
    let section = match group {
        Group::Section(id) if menu::section_has_actions(app) => Some(id.clone()),
        _ => None,
    };
    if let Some(id) = &section {
        let label = format!("Actions for section {title}");
        line = line.action(
            more(k, &label, Target::Section(id.clone()))
                .no_focus_ring()
                .group_opacity(0.0, 1.0),
        );
    }
    if let Some(closed) = closed {
        let group = group.clone();
        line = line
            .collapsed(closed)
            .on_toggle(move |app: &mut App, _| flip(app, &group));
    }
    let mut line = line
        .build(k)
        .key(key.to_owned())
        .description(match count {
            1 => "1 conversation".to_owned(),
            n => format!("{n} conversations"),
        })
        .h(HEADING)
        .focus_ring(2.0, -2.0, k.c.border_focus)
        .hover_group();
    if let Some(closed) = closed {
        let group = group.clone();
        // Selecting a heading only opens or closes it, by arrow key as well.
        line = line
            .focusable(true)
            .on_key(move |app: &mut App, key: &KeyEvent, _| {
                let turn = match key.key {
                    Key::Right => closed,
                    Key::Left => !closed,
                    _ => false,
                };
                if turn {
                    flip(app, &group);
                }
                turn
            });
    }
    if let Some(id) = section {
        let target = Target::Section(id.clone());
        line = line
            .on_secondary_press(move |app: &mut App, at, _| menu::open(app, target.clone(), at));
        if can_drag(app) && actions::can_move_section(app) {
            line = line
                .drag_payload(Dragged::Section(id))
                .drag_preview_label(title.to_owned());
        }
    }
    droppable(app, k, line, key, group, None, HEADING)
}

/// The one name field, wherever it's open.
fn editor(app: &App, k: &Kit) -> El {
    let state = &app.features.sidebar;
    let (label, back) = match state.edit.as_ref().map(|edit| &edit.subject) {
        Some(Subject::Thread(id)) => ("Conversation name", Some(id.clone())),
        Some(Subject::Section(id)) => ("Section name", Some(Group::Section(id.clone()).key())),
        _ => ("New section name", None),
    };
    let mut field = row()
        .key("editor")
        .w_full()
        .child(
            TextInput::new(&state.draft)
                .label(label)
                .placeholder(label)
                .width(None)
                .on_edit(|app: &mut App| &mut app.features.sidebar.draft)
                .on_submit(|app: &mut App, _: &mut Tx| actions::save(app))
                .on_key(|app: &mut App, key: &KeyEvent, tx: &mut Tx| {
                    let close = key.key == Key::Escape;
                    if close {
                        actions::cancel(app, tx);
                    }
                    close
                })
                .build(k)
                .key(EDITOR),
        )
        .on_focus_within_change(|app: &mut App, within, _| {
            if !within {
                actions::left(app);
            }
        });
    if let Some(back) = back {
        field = field.focus_return(back);
    }
    field
}

// Dragging. A search hides rows, so an order made there would mislead.

fn can_drag(app: &App) -> bool {
    let state = &app.features.sidebar;
    actions::can_place(app) && state.search.text.trim().is_empty() && state.edit.is_none()
}

fn droppable(
    app: &App,
    k: &Kit,
    line: El,
    key: &str,
    group: &Group,
    target: Option<String>,
    height: f32,
) -> El {
    if !can_drag(app) || *group == Group::Archived {
        return line;
    }
    // Only pins, section members and sections have an order. Elsewhere the
    // line under the heading says “in here”.
    let ordered = target.is_some() && matches!(group, Group::Pinned | Group::Section(_));
    let marked = if ordered || target.is_none() {
        key.to_owned()
    } else {
        group.key()
    };
    let side = move |dragged: &Dragged, at: PointerEvent| match dragged {
        Dragged::Thread(_) if !ordered => true,
        _ => at.y > height / 2.0,
    };
    let (g, t) = (group.clone(), target.clone());
    let accepts = move |app: &App, payload: &DragPayload| {
        payload.downcast_ref::<Dragged>().is_some_and(|dragged| {
            [false, true]
                .into_iter()
                .any(|after| actions::drop_on(app, dragged, &g, t.as_deref(), after).is_some())
        })
    };
    let (g, t, m) = (group.clone(), target.clone(), marked);
    let hover = move |app: &mut App, hover: &PayloadHover, _: &mut Tx| {
        let found = hover
            .downcast_ref::<Dragged>()
            .zip(hover.point())
            .filter(|_| !hover.left())
            .and_then(|(dragged, at)| {
                let after = side(dragged, at);
                actions::drop_on(app, dragged, &g, t.as_deref(), after).map(|_| Mark {
                    row: m.clone(),
                    after,
                })
            });
        let mark = &mut app.features.sidebar.mark;
        // Leaving one row must not clear the mark the next one already set.
        if found.is_some() || mark.as_ref().is_some_and(|mark| mark.row == m) {
            *mark = found;
        }
    };
    let (g, t) = (group.clone(), target);
    let line = line
        .accepts_payload(accepts)
        .on_payload_hover(hover)
        .on_payload_drop_as(move |app: &mut App, dragged: &Dragged, at, _| {
            app.features.sidebar.mark = None;
            if let Some(action) =
                actions::drop_on(app, dragged, &g, t.as_deref(), side(dragged, at))
            {
                actions::dropped(app, action);
            }
        });
    match &app.features.sidebar.mark {
        Some(mark) if mark.row == key => line.child(
            el().key("drop-line")
                .w_full()
                .h(2.0)
                .radius(1.0)
                .fill(k.c.bg_accent)
                .absolute(0.0, if mark.after { height - 2.0 } else { 0.0 })
                .a11y_hidden(),
        ),
        _ => line,
    }
}
