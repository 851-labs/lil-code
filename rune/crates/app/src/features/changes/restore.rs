//! Undo what one turn did to one file. The server shows the exact patch it
//! would undo, and refuses if the file has changed since.

use super::{
    access,
    patch::{self, Files},
    words, writes,
};
use crate::ui::Says as _;
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure, Gate, Prepared, fresh_id,
    model::{Activity, Open, Thread},
    protocol::{Access, PreviewRestore, RestoreFile, RestorePreview, methods},
};
use rune::{El, Icon, Tx, col, row, text};
use rune_kit::{ButtonVariant, Callout, Kit};

/// An arrow going back around.
pub(super) static ICON: Icon = Icon {
    name: "changes-restore",
    view: 16.0,
    body: r#"<path d="M5.5 3 2.5 6l3 3M3 6h6.25a3.75 3.75 0 0 1 0 7.5H6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// A restore whose outcome isn't known.
struct Lost {
    request: String,
    /// The preview it was sent with. Later previews are compared with this one.
    state: String,
    /// The server says someone else wrote the file at the same moment.
    conflict: bool,
    outcome: Outcome,
}

/// What the file looks like now, compared with the preview.
enum Outcome {
    /// It was a restore from another turn, so this preview can't tell.
    Elsewhere,
    /// Waiting for a fresh look.
    Checking,
    /// Still exactly as previewed, so nothing happened.
    Untouched,
    /// The turn's version is gone. It was probably restored.
    Moved,
}

pub(super) struct Restore {
    turn: String,
    path: String,
    gate: Gate,
    preview: Option<(String, String)>,
    pub(super) files: Files,
    failure: Option<Failure>,
    sending: bool,
    lost: Option<Lost>,
}

#[cfg(test)]
impl Restore {
    pub(super) fn busy(&self) -> bool {
        self.gate.busy()
    }
}

/// Whether this conversation's files can be restored from here at all.
pub(super) fn possible(app: &App, thread: &Thread) -> bool {
    let project = thread.project_id.as_deref();
    project.is_some_and(|project| !access::ended(app, project))
        && thread.imported.is_none()
        && thread.access == Open::Known(Access::Edit)
        && thread.status.activity() == Activity::Finished
        && app.owns(thread)
        && app.allows(methods::CHANGES_PREVIEW, project)
        && app.allows(methods::CHANGES_RESTORE, project)
}

fn current(app: &mut App) -> Option<&mut Restore> {
    app.features.changes.turns.restore.as_mut()
}

/// The open page, if it's still about the same file.
fn same<'a>(app: &'a mut App, turn: &str, path: &str) -> Option<&'a mut Restore> {
    current(app).filter(|page| page.turn == turn && page.path == path)
}

pub(super) fn open(app: &mut App, turn: String, path: String) {
    app.features.changes.turns.restore = Some(Restore {
        turn,
        path,
        gate: Gate::default(),
        preview: None,
        files: Files::default(),
        failure: None,
        sending: false,
        lost: None,
    });
    adopt(app);
    preview(app);
}

/// Take up an earlier restore of this file that was never confirmed, even
/// one sent before leaving the page or restarting the app.
fn adopt(app: &mut App) {
    let Some(page) = &app.features.changes.turns.restore else {
        return;
    };
    let Some(waiting) = writes::restore(app, &page.path).filter(|waiting| !waiting.sending) else {
        return;
    };
    let here = waiting.write.text("turnId") == Some(&page.turn);
    let lost = Lost {
        state: waiting
            .write
            .text("expectedState")
            .unwrap_or_default()
            .to_owned(),
        conflict: waiting
            .failure
            .is_some_and(|failure| failure.is("restore_conflict")),
        outcome: if here {
            Outcome::Checking
        } else {
            Outcome::Elsewhere
        },
        request: waiting.write.request,
    };
    if let Some(page) = current(app) {
        page.lost = Some(lost);
    }
}

/// The recovery list in the main view can also settle a lost restore.
pub(super) fn settled_elsewhere(app: &mut App) {
    let page = app.features.changes.turns.restore.as_ref();
    let Some(lost) = page.and_then(|page| page.lost.as_ref()) else {
        return;
    };
    if !writes::unconfirmed(app, &lost.request) {
        if let Some(page) = current(app) {
            page.lost = None;
        }
        adopt(app);
        preview(app);
    }
}

fn close(app: &mut App) {
    app.features.changes.turns.restore = None;
    app.follow = Some(("turn-files".into(), &["restore-back", "restore-body"]));
}

/// A restore that was lost went through.
pub(super) fn resumed(app: &mut App, item: &Prepared) {
    if item.method != methods::CHANGES_RESTORE.name() {
        return;
    }
    let sent = serde_json::from_str::<RestoreFile>(item.body());
    if sent.is_ok_and(|sent| same(app, &sent.turn_id, &sent.path).is_some()) {
        close(app);
    }
}

fn target(app: &App) -> Option<(String, String)> {
    let thread = app.thread()?;
    Some((thread.thread_id.clone(), thread.project_id.clone()?))
}

fn preview(app: &mut App) {
    let generation = app.features.changes.generation;
    let Some((thread_id, project_id)) = target(app) else {
        return;
    };
    let Some(page) = current(app) else {
        return;
    };
    let Some(ticket) = page.gate.begin() else {
        return;
    };
    let (turn, path) = (page.turn.clone(), page.path.clone());
    let query = PreviewRestore {
        project_id: project_id.clone(),
        thread_id,
        turn_id: turn.clone(),
        path: path.clone(),
    };
    access::read(
        app,
        methods::CHANGES_PREVIEW,
        query,
        &project_id,
        move |app, result| {
            let work = async move {
                result.map(|preview: RestorePreview| {
                    let files = patch::changes(vec![preview.change]);
                    (preview.action, preview.expected_state, files)
                })
            };
            app.link.run(work, move |app, result| {
                if app.features.changes.generation != generation {
                    return;
                }
                let Some(page) = same(app, &turn, &path) else {
                    return;
                };
                let Some(again) = page.gate.finish(ticket) else {
                    return;
                };
                settle(page, result);
                if again {
                    preview(app);
                }
            });
        },
    );
}

fn settle(page: &mut Restore, result: Result<(String, String, patch::Parsed), Failure>) {
    let before = page.preview.take();
    match result {
        Ok((action, state, files)) => {
            if let Some(lost) = &mut page.lost
                && !matches!(lost.outcome, Outcome::Elsewhere)
            {
                lost.outcome = if lost.state == state {
                    Outcome::Untouched
                } else {
                    Outcome::Moved
                };
            }
            page.failure = None;
            page.files = Files::new(files);
            page.preview = Some((action, state));
        }
        Err(failure) => {
            page.preview = before;
            if let Some(Lost { outcome, .. }) = &mut page.lost
                && failure.is("stale_state")
            {
                if !matches!(outcome, Outcome::Elsewhere) {
                    *outcome = Outcome::Moved;
                }
                page.failure = None;
            } else {
                page.failure = Some(failure);
            }
        }
    }
}

/// What restoring does, in words. `None` when this build can't tell.
fn plan(action: &str, path: &str) -> Option<String> {
    let path = words::name(path);
    Some(match action {
        "replace" => format!("Puts {path} back to how it was before this turn."),
        "recreate" => format!("Brings back {path}, which this turn deleted."),
        "remove" => format!("Deletes {path}, which this turn created."),
        _ => return None,
    })
}

fn ask(app: &mut App) {
    let Some(page) = current(app) else {
        return;
    };
    let Some((action, state)) = page.preview.clone() else {
        return;
    };
    let Some(plan) = plan(&action, &page.path) else {
        return;
    };
    let removes = action == "remove";
    let (turn, path) = (page.turn.clone(), page.path.clone());
    app.ask(Confirm {
        title: if removes {
            "Delete this file?".into()
        } else {
            "Restore this file?".into()
        },
        body: format!("{plan} Anything already staged stays as it is."),
        action: if removes {
            "Delete file".into()
        } else {
            "Restore file".into()
        },
        danger: true,
        run: Box::new(move |app| {
            app.focus = Some("restore-back".into());
            send(app, turn, path, state);
        }),
    });
}

fn send(app: &mut App, turn: String, path: String, state: String) {
    let Some((thread_id, project_id)) = target(app) else {
        return;
    };
    if writes::restore(app, &path).is_some() {
        return writes::refused(app);
    }
    let request_id = fresh_id();
    let Some(page) = same(app, &turn, &path) else {
        return;
    };
    if std::mem::replace(&mut page.sending, true) {
        return;
    }
    page.failure = None;
    let sent = state.clone();
    let input = RestoreFile {
        request_id: request_id.clone(),
        project_id: project_id.clone(),
        thread_id,
        turn_id: turn.clone(),
        path: path.clone(),
        expected_state: state,
    };
    let label = format!("Restore {}", words::name(&path));
    let what = label.clone();
    writes::send(
        app,
        methods::CHANGES_RESTORE,
        input,
        &project_id,
        label,
        move |app, result| {
            if result.is_ok() {
                app.notify(format!("Restored {}", words::name(&path)));
            }
            let Some(page) = same(app, &turn, &path) else {
                if let Err(failure) = result {
                    writes::missed(app, &what, &failure);
                }
                return;
            };
            page.sending = false;
            match result {
                Ok(_) => close(app),
                Err(failure) if failure.uncertain() => {
                    page.lost = Some(Lost {
                        request: request_id,
                        state: sent,
                        conflict: failure.is("restore_conflict"),
                        outcome: Outcome::Checking,
                    });
                    preview(app);
                }
                Err(failure) => {
                    // Whatever was previewed no longer holds.
                    if failure.is("stale_state") {
                        page.preview = None;
                        page.files = Files::default();
                    }
                    page.failure = Some(failure);
                }
            }
        },
    );
}

pub(super) fn view(app: &App, k: &Kit) -> El {
    let Some(page) = &app.features.changes.turns.restore else {
        return col();
    };
    let mut head = col().w_full().px(12.0).pb(8.0).gap(8.0).child(
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(ui::icon_button(
                k,
                "restore-back",
                &rune_kit::glyphs::CHEVRON_LEFT,
                "Back to changes",
                |app: &mut App, tx: &mut Tx| {
                    app.features.changes.turns.restore = None;
                    tx.focus_when_shown("turn-files", tx.by_keys());
                },
            ))
            .child(
                text(format!("Restore {}", words::name(&page.path)))
                    .font(k.ty.ui_medium)
                    .color(k.c.text_base)
                    .truncate_head()
                    .shrink()
                    .min_w(0.0)
                    .role("heading")
                    .level(2),
            ),
    );
    // Asked for from another visit to this page, and not answered yet.
    let elsewhere =
        !page.sending && writes::restore(app, &page.path).is_some_and(|waiting| waiting.sending);
    if elsewhere {
        head = head.child(ui::note(k, "This file is already being restored.").key("elsewhere"));
    }
    if let Some(item) = &page.lost {
        head = head.child(lost(k, item, page.gate.busy()).key("lost"));
    } else if let Some(failure) = &page.failure {
        head = head.child(problem(k, failure).key("trouble"));
    }
    let known = page
        .preview
        .as_ref()
        .map(|(action, _)| (action, plan(action, &page.path)));
    // An old preview says nothing about a file that may already be restored.
    let holds = page
        .lost
        .as_ref()
        .is_none_or(|lost| matches!(lost.outcome, Outcome::Untouched));
    match &known {
        _ if !holds => {}
        Some((_, Some(plan))) => {
            head = head.child(ui::note(
                k,
                &format!("{plan} The changes below are undone. Anything already staged stays as it is."),
            ).wrap_anywhere().key("plan"));
        }
        Some((action, None)) => {
            head = head.child(
                Callout::warning().wrap_anywhere()
                    .title("This build can’t do this restore")
                    .description(format!(
                        "The server described it as “{}”, which this app doesn’t know. Update the app first.",
                        words::name(action)
                    ))
                    .build(k),
            );
        }
        None => {}
    }
    let thread = app.thread();
    let ready = page.lost.is_none()
        && writes::restore(app, &page.path).is_none()
        && !page.sending
        && !page.gate.busy()
        && page.failure.is_none()
        && matches!(&known, Some((_, Some(_))))
        && thread.is_some_and(|thread| possible(app, thread));
    let removes = matches!(&known, Some((action, _)) if *action == "remove");
    let foot = row()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .child(row().grow(1.0))
        .child(ui::button(
            k,
            "restore-again",
            "Preview again",
            ButtonVariant::Ghost,
            // Still on while it looks: a control that turns itself off drops
            // the keyboard focus. The gate folds repeats into one more look.
            !page.sending,
            |app, _| {
                if let Some(page) = current(app) {
                    page.failure = None;
                }
                preview(app);
            },
        ))
        .child(ui::button(
            k,
            "restore-file",
            if page.sending {
                "Restoring…"
            } else if removes {
                "Delete file…"
            } else {
                "Restore file…"
            },
            ButtonVariant::Danger,
            ready,
            |app, _| ask(app),
        ));
    let body = if !holds {
        col()
    } else if known.is_some() {
        patch::diff(app, k, "restore-diff", shown, shown_mut, |_, _, _| vec![])
    } else if page.gate.busy() {
        ui::loading(k, "Checking the file")
    } else {
        col()
    };
    col()
        .w_full()
        .h_full()
        .child(head)
        .child(
            body.key("restore-body")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        )
        .child(foot)
}

fn shown(app: &App) -> &Files {
    let turns = &app.features.changes.turns;
    turns
        .restore
        .as_ref()
        .map_or(&turns.files, |page| &page.files)
}

fn shown_mut(app: &mut App) -> &mut Files {
    let turns = &mut app.features.changes.turns;
    match &mut turns.restore {
        Some(page) => &mut page.files,
        None => &mut turns.files,
    }
}

fn problem(k: &Kit, failure: &Failure) -> El {
    let warn = |title: &str, words: &str| {
        Callout::warning()
            .wrap_anywhere()
            .says(title, words)
            .build(k)
            .role("alert")
    };
    match failure.code() {
        Some("stale_state") => warn(
            "The checkout changed",
            "The file, what’s staged or the current commit isn’t what this turn left, so this can’t be undone safely from here. It may already be restored. Open the file to check.",
        ),
        _ => words::trouble(k, failure),
    }
}

fn lost(k: &Kit, lost: &Lost, checking: bool) -> El {
    let (title, words) = match lost.outcome {
        _ if checking => ("Checking what happened", "The restore wasn’t confirmed."),
        _ if lost.conflict => (
            "The file changed while it was being restored",
            "Both versions were kept. Look beside it for hidden files that start with .lil-restore- and compare them before doing anything else.",
        ),
        Outcome::Elsewhere => (
            "An earlier restore isn’t confirmed",
            "It put this file back to before a different turn. Open the file to see what happened before restoring it again.",
        ),
        Outcome::Checking => (
            "The restore wasn’t confirmed",
            "The file couldn’t be checked either. Open it, and look beside it for hidden files that start with .lil-restore-, before trying again.",
        ),
        Outcome::Untouched => (
            "Nothing was restored",
            "The file is still exactly as previewed. You can try again.",
        ),
        Outcome::Moved => (
            "The checkout is different now",
            "The file was probably restored, but staging or committing can look the same. Open it to be sure, and look beside it for hidden files that start with .lil-restore-.",
        ),
    };
    let request = lost.request.clone();
    Callout::warning()
        .wrap_anywhere()
        .says(title, words)
        .child(row().key("restore-checked-row").pt(6.0).child(ui::button(
            k,
            "restore-checked",
            "I checked it",
            ButtonVariant::Neutral,
            !checking,
            move |app, _| {
                app.dismiss(&request);
                app.focus = Some("restore-back".into());
                if let Some(page) = current(app) {
                    page.lost = None;
                    page.failure = None;
                }
                adopt(app);
                preview(app);
            },
        )))
        .build(k)
        .role("alert")
}
