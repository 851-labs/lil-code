//! The panel: consent, tabs, the grid and what to do when something is off.

use super::{
    Menu, Place, State, agree, close, draw, input, open, place, project,
    screen::Size,
    select, session,
    session::{Gap, Session, Shell},
    shown,
};
use crate::ui::Says as _;
use crate::{App, Section, ui};
use lil_rune_core::{
    Failure,
    protocol::methods::{TERMINAL_LIST, TERMINAL_OPEN},
};
use rune::{
    Align, Cursor, Cx, Drag, El, Icon, ImePurpose, KeyEvent, PointerButton, PointerEvent,
    TextDecoration, Tx, WheelEvent, col, el, grid, row, text,
};
use rune_kit::{
    ButtonVariant, Callout, IconButtonMetrics, Kit, Menu as Popup, MenuItem, context_menu, glyphs,
    shell::{TabItem, TabItemStatus, TabOrientation, TabOverflow, TabStrip},
};

const PAD: f32 = 10.0;
/// Around the frame, and between the frame and the text in it.
const SIDE: f32 = 8.0;
const INSET: f32 = 8.0;
/// The tabs and the space under them.
const BAR: f32 = 34.0;
/// Above and below the words in the footer.
const FOOTER: (f32, f32) = (6.0, 8.0);
/// How a person refers to the computer the shell runs on.
const COMPUTER: &str = if cfg!(target_os = "macos") {
    "Mac"
} else {
    "computer"
};

static PROMPT: Icon = Icon {
    name: "terminal-prompt",
    view: 16.0,
    body: r#"<path d="M3.5 4.5L7 8L3.5 11.5M8.5 11.5H12.5" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static MORE: Icon = Icon {
    name: "terminal-more",
    view: 16.0,
    body: r#"<path d="M3.5 8H3.51M8 8H8.01M12.5 8H12.51" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/>"#,
};

/// The Terminal panel.
pub fn pane(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let page = col()
        .key("terminal")
        .w_full()
        .h_full()
        // The panel can also open from a shortcut that only moves the panel.
        .on_mount(|app: &mut App, _| shown(app))
        .child(body(app, k, cx, layer));
    if app.features.terminal.current().is_some() {
        return page;
    }
    // Work out the size a first terminal will get, so its shell starts with it
    // instead of being resized while it prints its prompt.
    let look = draw::Look::new(k, cx.env().scale);
    let chrome = BAR + FOOTER.0 + k.ty.small.line_height + FOOTER.1;
    page.on_layout_tx(move |app: &mut App, [_, _, w, h], tx: &mut Tx| {
        let state = &mut app.features.terminal;
        if state.current().is_none() {
            state.size = look.fit(w - 2.0 * (SIDE + INSET), h - chrome - 2.0 * INSET);
        }
        tx.live_only();
    })
}

fn body(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let state = &app.features.terminal;
    let Some(id) = project(app) else {
        return ui::empty(
            k,
            "No project",
            "A terminal opens in a project’s folder, and this conversation doesn’t have one.",
        );
    };
    if !app.allows(TERMINAL_LIST, Some(&id)) {
        return ui::empty(
            k,
            "No terminal access",
            "This connection can’t use terminals. Connect with a token that includes terminal access.",
        );
    }
    let Some(project) = app.project(&id) else {
        return ui::empty(
            k,
            "Project not available",
            "This server doesn’t have the project’s folder, so a terminal can’t open in it.",
        );
    };
    if !project.trusted {
        return message(
            k,
            "This project isn’t trusted",
            "Terminals open only in projects you trust. Review the folder, then trust it in Settings.",
            Some(ui::button(
                k,
                "term-projects",
                "Open project settings",
                ButtonVariant::Neutral,
                true,
                |app, _| app.open_settings(Section::Projects),
            )),
        );
    }
    // With no output left to read, go straight back to the question.
    if !state.consent.contains_key(&id) || (state.shells.is_empty() && super::ended(state)) {
        return consent(app, k, &ui::visible(&project.name));
    }
    if !state.loaded {
        return match &state.failure {
            Some(failure) => trouble(
                k,
                ui::folder_failure(k, failure),
                "term-reload",
                "Try again",
            ),
            None => ui::loading(k, "Loading terminals"),
        };
    }
    if state.shells.is_empty() {
        let opening = state.opening.contains(&id);
        let can = app.allows(TERMINAL_OPEN, Some(&id)) && !opening;
        let failure = state.refused.as_ref().or(state.failure.as_ref());
        return message(
            k,
            "No open terminals",
            "Open one to run commands in this project.",
            Some(
                col()
                    .key("message-action")
                    .gap(12.0)
                    .items_center()
                    .child(ui::button(
                        k,
                        "term-first",
                        if opening {
                            "Opening…"
                        } else {
                            "New terminal"
                        },
                        ButtonVariant::Contrast,
                        can,
                        |app, _| open(app),
                    ))
                    .children(failure.map(|failure| ui::folder_failure(k, failure).max_w(420.0))),
            ),
        );
    }
    terminals(app, k, cx, layer)
}

/// A centered message with room for an action and long text.
fn message(k: &Kit, title: &str, detail: &str, action: Option<El>) -> El {
    col()
        .w_full()
        .h_full()
        .center()
        .gap(16.0)
        .padding(24.0)
        .child(
            col()
                .key("message-words")
                .w_full()
                .max_w(360.0)
                .gap(6.0)
                .child(centered(k, title, true))
                .child(centered(k, detail, false)),
        )
        .children(action)
}

fn centered(k: &Kit, words: &str, strong: bool) -> El {
    text(words.to_owned())
        .font(if strong { k.ty.body_medium } else { k.ty.ui })
        .color(if strong {
            k.c.text_base
        } else {
            k.c.text_muted
        })
        .w_full()
        .align(Align::Center)
        .wrap_anywhere()
}

fn trouble(k: &Kit, failure: El, key: &'static str, action: &str) -> El {
    col()
        .key("trouble")
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .child(failure)
        .child(row().child(ui::button(
            k,
            key,
            action,
            ButtonVariant::Neutral,
            true,
            move |app, _| {
                app.pass(key, "term-new");
                super::resume(app);
            },
        )))
}

/// Shells aren't sandboxed. Say so before the first one.
fn consent(app: &App, k: &Kit, name: &str) -> El {
    let state = &app.features.terminal;
    let count = state.shells.len();
    let point = |words: String| {
        row()
            .w_full()
            .gap(8.0)
            .child(text("•").font(k.ty.ui).color(k.c.text_faint))
            .child(
                text(words)
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .wrap_anywhere(),
            )
    };
    let mut card = ui::card(k)
        .max_w(400.0)
        .child(ui::heading(k, &format!("Use a terminal on this {COMPUTER}?"), ""))
        .child(ui::note(
            k,
            &format!("A terminal runs with your account’s full access to this {COMPUTER}. It isn’t limited to “{name}”."),
        ))
        .child(point(
            "Commands can read, change or delete anything you can, and use the network.".into(),
        ))
        .child(point(
            "The limits you set for agents don’t apply here.".into(),
        ))
        .child(point(
            "This applies to this project until you disconnect or quit.".into(),
        ));
    if super::ended(state) {
        card = card.child(ui::note(
            k,
            "This app’s access to terminals here ended. That happens when a project’s folder or trust changes.",
        ));
    } else if count > 0 {
        card = card.child(ui::note(
            k,
            &match count {
                1 => "1 terminal is already open in this project.".into(),
                count => format!("{count} terminals are already open in this project."),
            },
        ));
    }
    let label = if count == 0 {
        "Open terminal"
    } else {
        "Show terminals"
    };
    card = card.child(row().key("term-consent-row").child(ui::button(
        k,
        "term-consent",
        label,
        ButtonVariant::Contrast,
        true,
        |app, _| agree(app),
    )));
    col()
        .w_full()
        .h_full()
        .center()
        .padding(16.0)
        .child(card)
        .scroll(rune::ScrollSpec::default())
        .scroll_margin(ui::ROOM)
        .min_h(0.0)
}

fn status(shell: &Shell, session: Option<&Session>) -> Option<TabItemStatus> {
    if session.is_some_and(|session| session.held.is_some()) {
        return Some(TabItemStatus::Attention);
    }
    let failed = shell.exit_signal.is_some() || shell.exit_code.is_some_and(|code| code != 0);
    (!shell.running && failed).then_some(TabItemStatus::Failed)
}

fn terminals(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let state = &app.features.terminal;
    let thread = app.thread_id();
    let mut shells: Vec<&Shell> = state
        .shells
        .iter()
        .filter_map(|shell| state.shell(&shell.terminal_id))
        .collect();
    shells.sort_by_key(|shell| {
        (
            place(shell, thread),
            state.numbers.get(&shell.terminal_id).copied(),
        )
    });
    let tabs = shells.into_iter().map(|shell| {
        let id = &shell.terminal_id;
        let name = state.name(id);
        TabItem::new(id.clone(), name.clone())
            .icon(&PROMPT)
            .status(status(shell, state.sessions.get(id)))
            .description(format!("{}. {}", ending(shell), whereabouts(shell, thread)))
            .help_detail(whereabouts(shell, thread))
            .close_label(format!("Close {name}"))
    });
    let strip = TabStrip::new("term-tabs", TabOrientation::Horizontal)
        .tabs(tabs)
        .active(state.selected.as_deref())
        .overflow(TabOverflow::Scroll { fade_width: 24.0 })
        .viewport_width(cx.layout_size("term-tabs-box").map(|size| size[0]))
        .on_select(|app: &mut App, id: &str, _: &mut Tx| {
            let state = &mut app.features.terminal;
            if state.selected.as_deref() == Some(id) {
                // Its screen is here already, so there's nothing to wait for.
                app.focus = Some(format!("term-screen-{id}"));
                return;
            }
            state.wants_focus = true;
            select(app, id);
        })
        .on_close(|app: &mut App, id: &str, _: &mut Tx| close(app, id))
        .build(&roomy(k));
    let add = ui::icon_button(
        k,
        "term-new",
        &glyphs::PLUS,
        if project(app).is_some_and(|project| state.opening.contains(&project)) {
            "Opening terminal"
        } else {
            "New terminal"
        },
        |app, _| open(app),
    );
    let more = ui::icon_button(k, input::MENU, &MORE, "Terminal actions", |app, _| {
        app.features.terminal.menu = Some(Menu::Button);
    });
    let more = actions(
        k,
        state,
        Popup::new("term-menu")
            .label("Terminal actions")
            .trigger(more)
            .open(state.menu == Some(Menu::Button)),
    )
    .build(k, layer);
    // Keyed, so a notice above the grid doesn't replace it and take its focus.
    let bar = row()
        .key("term-bar")
        .w_full()
        .h(BAR)
        .items_center()
        .gap(2.0)
        .pl(8.0)
        .pr(8.0)
        .pb(6.0)
        .child(
            row()
                .key("term-tabs-box")
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(strip),
        )
        .child(add)
        .child(more);
    let ended = state.current().is_some_and(|(_, session)| {
        let failure = session.failure.as_ref();
        failure.is_some_and(Failure::revoked)
    });
    let page = col()
        .key("term-page")
        .w_full()
        .h_full()
        .child(bar)
        .children(
            state
                .refused
                .as_ref()
                .or(state
                    .failure
                    .as_ref()
                    .filter(|failure| !app.bannered(failure)))
                // The terminal below already says so, with the same way on.
                .filter(|failure| !(failure.revoked() && ended))
                .map(|failure| {
                    col()
                        .key("term-trouble")
                        .w_full()
                        .pl(PAD)
                        .pr(PAD)
                        .pb(8.0)
                        .gap(8.0)
                        .child(ui::folder_failure(k, failure))
                        .children(failure.revoked().then(|| {
                            row().key("term-resume-row").child(ui::button(
                                k,
                                "term-resume",
                                "Continue",
                                ButtonVariant::Neutral,
                                true,
                                |app, _| {
                                    app.pass("term-resume", "term-consent");
                                    super::resume(app);
                                },
                            ))
                        }))
                }),
        );
    match state.current() {
        Some((id, session)) => page
            .children(alerts(app, k, id, session))
            .child(screen(app, k, cx, layer, id, session))
            .child(footer(
                k,
                session,
                thread,
                state.focused && cx.window_focused(),
            )),
        None => page.child(ui::loading(k, "Loading terminal")),
    }
}

/// The kit's small close buttons are 20 points. These get the usual 24.
fn roomy(k: &Kit) -> Kit {
    let mut k = k.clone();
    let mut sizes = IconButtonMetrics::kit(&k);
    sizes.small = sizes.regular;
    k.metrics.icon_button = Some(sizes);
    k
}

fn ending(shell: &Shell) -> String {
    if shell.running {
        return "Running".into();
    }
    match (shell.exit_code, shell.exit_signal) {
        (_, Some(signal)) => format!("Stopped by signal {signal}"),
        (Some(code), None) => format!("Exited with code {code}"),
        (None, None) => "Exited, no code reported".into(),
    }
}

fn whereabouts(shell: &Shell, thread: Option<&str>) -> &'static str {
    match place(shell, thread) {
        Place::Here => "This conversation’s folder",
        Place::Project => "Project folder",
        Place::Elsewhere => "Another conversation’s folder",
    }
}

fn footer(k: &Kit, session: &Session, thread: Option<&str>, typing: bool) -> El {
    let shell = &session.shell;
    let size = session.screen.size();
    let part = |words: String| text(words).font(k.ty.small).color(k.c.text_muted);
    row()
        .key("term-footer")
        .w_full()
        .gap(12.0)
        .pl(PAD)
        .pr(PAD)
        .pt(FOOTER.0)
        .pb(FOOTER.1)
        .child(part(ending(shell)).role("status"))
        .child(
            part(whereabouts(shell, thread).into())
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        // Tab goes to the shell, so say how to get out while it does.
        .children(typing.then(|| part("Control-Tab leaves".into()).key("term-leave")))
        .child(part(format!("{}×{}", size.columns, size.rows)))
}

/// Things that need attention, above the output they're about.
fn alerts(app: &App, k: &Kit, id: &str, session: &Session) -> Option<El> {
    let act = |key: &str, label: &str, variant, run: fn(&mut App, &str)| {
        let id = id.to_owned();
        ui::button(k, key, label, variant, true, move |app, _| run(app, &id))
    };
    let mut list = vec![];
    if let Some(held) = &session.held {
        let detail = match &held.failure {
            Some(failure) if failure.is("internal") => "The server had a problem.",
            _ => "The reply was lost.",
        };
        let actions = row()
            .gap(8.0)
            .flex_wrap()
            .child(act(
                "term-resend",
                "Retry same input",
                ButtonVariant::Neutral,
                session::resend,
            ))
            .child(act(
                "term-discard",
                "Continue without it",
                ButtonVariant::Ghost,
                session::discard,
            ));
        list.push(
            Callout::warning().wrap_anywhere()
.says("Input may not have arrived", format!(
                    "{detail} Typing is paused, because typing it again could run a command twice. Check the output below. Retrying is safe: the server won’t run the same input twice."
                ))
                .child(actions.key("actions"))
                .build(k)
                .key("term-unsure")
                .role("alert"),
        );
    }
    if let Some(failure) = &session.input_failure {
        list.push(ui::folder_failure(k, failure).key("term-input-failure"));
    }
    let known = |failure: &&Failure| session.retrying && app.bannered(failure);
    if let Some(failure) = session.failure.as_ref().filter(|f| !known(f)) {
        let mut box_ = col()
            .key("term-failure")
            .w_full()
            .gap(8.0)
            .child(ui::folder_failure(k, failure));
        if session.retrying {
            box_ = box_.child(ui::note(k, "Trying again by itself."));
        } else if failure.revoked() {
            box_ = box_.child(row().key("term-reread-row").child(act(
                "term-reread",
                "Continue",
                ButtonVariant::Neutral,
                |app, _| {
                    app.pass("term-reread", "term-consent");
                    super::resume(app);
                },
            )));
        } else if !failure.is("not_found") {
            box_ = box_.child(row().key("term-reread-row").child(act(
                "term-reread",
                "Reload output",
                ButtonVariant::Neutral,
                |app, id| {
                    app.pass("term-reread", format!("term-screen-{id}"));
                    session::reload(app, id);
                },
            )));
        }
        list.push(box_);
    }
    if session.resize_failed() {
        list.push(
            Callout::warning()
                .wrap_anywhere()
                .says(
                    "The size didn’t change",
                    "The program still draws for the old size.",
                )
                .child(row().key("term-resize-row").child(act(
                    "term-resize",
                    "Try again",
                    ButtonVariant::Neutral,
                    session::retry_resize,
                )))
                .build(k)
                .key("term-size")
                .role("status"),
        );
    }
    if let Some(gap) = session.gap {
        let words = match gap {
            Gap::Before => "Earlier output is no longer available.",
            Gap::Skipped => {
                "Some output is missing. The server keeps only the latest part, so what you see may be incomplete."
            }
        };
        let id = id.to_owned();
        list.push(
            Callout::neutral()
                .wrap_anywhere()
                .description(words)
                .label(words)
                .trailing(ui::icon_button(
                    k,
                    "term-gap-hide",
                    &glyphs::CLOSE,
                    "Hide this note",
                    move |app, _| {
                        with(app, &id, |session| session.gap = None);
                        app.focus = Some(format!("term-screen-{id}"));
                    },
                ))
                .build(k)
                .key("term-gap")
                .role("status"),
        );
    }
    (!list.is_empty()).then(|| {
        col()
            .key("term-alerts")
            .w_full()
            .gap(8.0)
            .pl(PAD)
            .pr(PAD)
            .pb(8.0)
            .children(list)
    })
}

fn screen(
    app: &App,
    k: &Kit,
    cx: &mut Cx<App>,
    layer: &mut Vec<El>,
    id: &str,
    session: &Session,
) -> El {
    let state = &app.features.terminal;
    let look = draw::Look::new(k, cx.env().scale);
    let cell = look.cell;
    let focused = state.focused && cx.window_focused();
    let (rows, caret) = draw::rows(&session.screen, &look, focused);
    let columns = session.screen.size().columns;
    let name = state.name(id);

    // While it can't be resized, as when disconnected, more rows than fit may be
    // drawn.
    let size = session.screen.size();
    let fits = state.size;
    let above = session.screen.above(fits);
    let top = -f32::from(above) * cell.1;

    let mut surface = grid(columns, cell.0, cell.1, rows)
        .key(format!("term-screen-{id}"))
        .absolute(0.0, top)
        .w_full()
        .label(name.clone())
        .description("Control Tab leaves the terminal")
        .focusable(true)
        .no_focus_ring()
        .cursor(Cursor::Text)
        .on_mount({
            let key = format!("term-screen-{id}");
            let tab = format!("t-{id}");
            move |app: &mut App, tx: &mut Tx| {
                tx.scroll_into_view_in("term-tabs-box", tab.clone());
                // Whoever went on to type elsewhere mustn't type into a shell.
                let near = tx.focused().is_none() || tx.focus_within("terminal");
                if std::mem::take(&mut app.features.terminal.wants_focus) && near {
                    tx.focus(key.clone(), false);
                }
            }
        })
        .on_unmount({
            let id = id.to_owned();
            move |app: &mut App, _: &mut Tx| {
                let state = &mut app.features.terminal;
                if state.selected.as_ref() == Some(&id) {
                    state.focused = false;
                }
            }
        });
    surface = if session.screen.hidden(fits) > 0 {
        surface.h(f32::from(size.rows) * cell.1)
    } else {
        surface.h_full()
    };
    if let Some((column, row)) = caret {
        surface = surface.grid_caret(column, row);
    }
    let own = || id.to_owned();
    let (key, drag, wheel, focus) = (own(), own(), own(), own());
    surface = surface
        .on_key(move |app: &mut App, event: &KeyEvent, tx: &mut Tx| {
            input::key(app, &key, event, tx)
        })
        .on_focus_change(move |app: &mut App, on, _: &mut Tx| input::focus(app, &focus, on))
        .pointer_buttons([PointerButton::Middle])
        .on_drag(move |app: &mut App, event: &mut Drag, tx: &mut Tx| {
            input::drag(app, &drag, cell, event, tx);
        })
        .on_wheel(move |app: &mut App, event: WheelEvent, _: &mut Tx| {
            input::wheel(app, &wheel, cell, event)
        })
        .on_secondary_press_local(|app: &mut App, event: PointerEvent, _: &mut Tx| {
            input::menu(app, event.window());
        });
    let point = match state.menu {
        Some(Menu::At(point)) => Some(point),
        _ => None,
    };
    // Beside the grid, not around it, so the grid keeps filling the panel.
    let corner = el().absolute(0.0, 0.0).size(0.0, 0.0);
    let popup = actions(k, state, context_menu("term-context", corner, point)).build(k, layer);

    let measured = own();
    let fit = look.clone();
    let mut area = el()
        .key("term-area")
        .w_full()
        .h_full()
        .clip_soft(0.0)
        .on_layout_tx(move |app: &mut App, [_, _, w, h], tx: &mut Tx| {
            let size = fit.fit(w, h);
            if size.is_some() && app.features.terminal.size != size {
                app.features.terminal.size = size;
                session::resize(app, &measured);
                // Which rows show depends on it until the shell has it too.
                return;
            }
            tx.live_only();
        })
        .child(surface)
        .child(popup);
    // A program that hides its caret, to draw its own, still takes composed text.
    let place = caret.or_else(|| session.screen.caret_at());
    if let Some((column, line)) = place.filter(|_| focused && session.shell.running) {
        let (x, y) = (f32::from(column) * cell.0, f32::from(line) * cell.1 + top);
        area = area.child(
            el().key("term-ime")
                .absolute(x, y)
                .size(cell.0, cell.1)
                .a11y_hidden()
                .ime_cursor()
                .ime_option_as_alt(state.option_is_meta)
                .ime_purpose(ImePurpose::Terminal),
        );
        if !state.composing.is_empty() {
            area = area.child(
                text(state.composing.clone())
                    .key("term-composing")
                    .font(look.style)
                    .color(k.c.text_base)
                    .text_decoration(TextDecoration::underline(0..state.composing.len()))
                    .absolute(x, y)
                    .fill(look.back),
            );
        }
    }
    let back = session.screen.back(fits);
    if back != 0 || above < session.screen.hidden(fits) {
        area = area.child(thumb(k, id, session, fits, cell.1));
    }
    if back > 0 {
        area = area.child(latest(k, id));
    }
    let edge = if focused {
        k.c.border_strong
    } else {
        k.c.border_weak
    };
    col()
        .key("term-frame")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .pl(SIDE)
        .pr(SIDE)
        .child(
            col()
                .w_full()
                .h_full()
                .padding(INSET)
                .radius(k.radius.md)
                .fill(look.back)
                .border(1.0, edge)
                .child(area),
        )
}

/// Where the view is in the scrollback, shown only while away from the end.
fn thumb(k: &Kit, id: &str, session: &Session, fits: Option<Size>, cell: f32) -> El {
    let rows = session.screen.size().rows;
    let shown = f32::from(fits.map_or(rows, |fits| fits.rows.min(rows)));
    let hidden = f32::from(session.screen.hidden(fits));
    let history = session.screen.history() as f32;
    let total = history + hidden + shown;
    let above = history - session.screen.offset() as f32 + f32::from(session.screen.above(fits));
    let track = shown * cell;
    let length = (track * shown / total).max(16.0);
    let top = (track - length) * above / (total - shown).max(1.0);
    let (id, way) = (id.to_owned(), (track - length, total - shown));
    // Easier to hit than it looks.
    row()
        .key("term-thumb")
        .pin(None, Some(top), Some(0.0), None)
        .size(14.0, length)
        .justify_end()
        .on_drag(move |app: &mut App, event: &mut Drag, _: &mut Tx| {
            input::thumb(app, &id, way, event);
        })
        .child(
            el().key("bar")
                .size(4.0, length)
                .radius(2.0)
                .fill(k.c.border_strong),
        )
        .a11y_hidden()
}

fn latest(k: &Kit, id: &str) -> El {
    let id = id.to_owned();
    row()
        .key("term-latest-row")
        .pin(Some(0.0), None, Some(0.0), Some(4.0))
        .justify_center()
        .child(ui::button(
            k,
            "term-latest",
            "Go to latest output",
            ButtonVariant::Neutral,
            true,
            move |app, tx| {
                if let Some(session) = app.features.terminal.sessions.get_mut(&id) {
                    session.screen.latest();
                }
                tx.focus(format!("term-screen-{id}"), false);
            },
        ))
}

fn actions(k: &Kit, state: &State, menu: Popup) -> Popup {
    let menu = menu.on_close(|app: &mut App| app.features.terminal.menu = None);
    let Some((id, session)) = state.current() else {
        return menu;
    };
    let live = session.shell.running && session.held.is_none();
    let item = |key: &str, label: &str, on: bool, run: fn(&mut App, &str, &mut Tx)| {
        let id = id.to_owned();
        MenuItem::new(label)
            .key(key)
            .lead(ui::mark(k))
            .disabled(!on)
            .on_select_tx(move |app: &mut App, tx: &mut Tx| {
                app.features.terminal.menu = None;
                run(app, &id, tx);
            })
    };
    let keys = if cfg!(target_os = "macos") {
        ["⌘C", "⌘V", "⌘A"]
    } else {
        ["Ctrl+Shift+C", "Ctrl+Shift+V", "Ctrl+Shift+A"]
    };
    let mut menu = menu
        .item(
            item(
                "copy",
                "Copy",
                session.screen.selected().is_some(),
                |app, id, tx| {
                    input::copy(app, id, tx);
                },
            )
            .shortcut(keys[0]),
        )
        .item(item("paste", "Paste", live, |_, id, tx| input::paste(id, tx)).shortcut(keys[1]))
        .item(
            item("all", "Select all", true, |app, id, _| {
                with(app, id, |session| session.screen.select_all());
            })
            .shortcut(keys[2]),
        )
        .separator_keyed("term-sep-view")
        .item(item(
            "clear",
            "Clear scrollback",
            session.screen.history() > 0,
            |app, id, _| {
                with(app, id, |session| session.screen.clear_history());
            },
        ))
        .item(item("reset", "Reset display", true, |app, id, _| {
            with(app, id, |session| session.screen.reset());
        }))
        .separator_keyed("term-sep-options");
    if cfg!(target_os = "macos") {
        menu = menu.item(
            item("meta", "Use Option as Meta", true, |app, _, _| {
                let state = &mut app.features.terminal;
                state.option_is_meta = !state.option_is_meta;
            })
            .checked(state.option_is_meta),
        );
    }
    menu.item(
        item("answers", "Answer program queries", live, |app, id, _| {
            with(app, id, |session| session.answers = !session.answers);
        })
        .description("Lets output send short replies to the shell")
        .checked(session.answers),
    )
    .separator_keyed("term-sep-close")
    .item(item("close", "Close terminal", true, |app, id, _| close(app, id)).danger(true))
}

fn with(app: &mut App, id: &str, change: impl FnOnce(&mut Session)) {
    if let Some(session) = app.features.terminal.sessions.get_mut(id) {
        change(session);
    }
}
