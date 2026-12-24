//! Bring in one Codex or Claude session as read-only history. The server
//! reads the file, so the app only names it. An import must carry the digest
//! of the exact text that was reviewed.

use crate::ui::{Marked as _, Says as _};
use crate::{App, Route, Section, app::Outcome, features::sidebar, ui};
use lil_rune_core::{
    Failure, Gate, fresh_id,
    model::Kept,
    protocol::{
        ImportSession, PreviewSession, SessionImported, SessionSource,
        methods::{SESSION_IMPORT, SESSION_PREVIEW},
    },
};
use rune::{El, FileDialogOptions, TextEdit, Tx, col, row, text};
use rune_kit::{
    ButtonVariant, Callout, Checkbox, Kit, SegmentedControl, Select, SelectAppearance,
    SelectOption, SelectState, TextInput,
};
use serde::Deserialize;
use std::path::PathBuf;

/// Messages drawn at once. A session can hold 1,024.
pub(super) const PAGE: usize = 25;
/// Characters of one message drawn before asking for the rest.
const LONG: usize = 3000;

const SOURCES: [(SessionSource, &str); 2] = [
    (SessionSource::Codex, "Codex"),
    (SessionSource::Claude, "Claude Code"),
];

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Origin {
    pub fingerprint: String,
    pub preview_digest: String,
}

#[derive(Clone, Deserialize)]
pub(super) struct Message {
    pub role: String,
    pub text: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Preview {
    pub origin: Origin,
    pub messages: Vec<Message>,
    pub redacted_messages: u32,
}

/// What was read, and exactly which selection it came from.
pub(super) struct Review {
    selection: PreviewSession,
    pub preview: Preview,
}

#[derive(Default)]
pub(super) struct State {
    source: usize,
    project: Option<String>,
    projects: SelectState,
    pub path: TextEdit,

    gate: Gate,
    pub review: Option<Review>,
    pub failure: Option<Failure>,
    /// The session changed after an earlier review.
    pub changed: bool,
    pub confirmed: bool,
    page: usize,
    /// The one long message shown whole.
    whole: Option<usize>,
    pub importing: bool,
}

impl State {
    /// Keep what was chosen. The session has to be reviewed again.
    pub fn forget(&mut self) {
        *self = Self {
            source: self.source,
            project: self.project.take(),
            path: std::mem::take(&mut self.path),
            ..Self::default()
        };
    }

    /// The selection changed, so nothing reviewed applies to it.
    fn reset(&mut self) {
        self.gate.reset();
        self.review = None;
        self.failure = None;
        self.changed = false;
        self.unread();
    }

    fn unread(&mut self) {
        self.confirmed = false;
        self.page = 0;
        self.whole = None;
    }
}

fn state(app: &mut App) -> &mut State {
    &mut app.features.devices.import
}

/// The server only reads sessions for a project trusted on this device.
fn choices(app: &App) -> Vec<(&str, &str, &str)> {
    let projects = app.shared.projects.iter().filter(|p| p.trusted);
    projects
        .filter_map(|p| Some((p.project_id.as_str(), p.name.as_str(), p.path.as_deref()?)))
        .collect()
}

fn project(app: &App) -> Option<String> {
    let choices = choices(app);
    let chosen = app.features.devices.import.project.as_deref();
    let found = choices.iter().find(|(id, ..)| Some(*id) == chosen);
    match (found, &choices[..]) {
        (Some((id, ..)), _) => Some((*id).to_owned()),
        (None, [(id, ..)]) => Some((*id).to_owned()),
        _ => None,
    }
}

// Actions

fn choose(app: &mut App, tx: &mut Tx) {
    let codex = state(app).source == 0;
    let folder = if codex {
        ".codex/sessions"
    } else {
        ".claude/projects"
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let options = FileDialogOptions {
        title: "Choose a session".into(),
        directory: home.map(|home| home.join(folder)),
        add_to_recent: false,
        ..FileDialogOptions::default()
    }
    .filter("Session", &["jsonl"]);
    tx.open_file(options, |app: &mut App, answer, _| {
        let failure = match answer {
            Ok(None) => return,
            Ok(Some(path)) => match path.to_str() {
                Some(path) => {
                    state(app).path.replace_text(path);
                    state(app).reset();
                    return;
                }
                None => "This file’s name can’t be used. Rename it and try again.",
            },
            Err(_) => "The file picker didn’t open. Type the path instead.",
        };
        state(app).failure = Some(Failure::Invalid(failure.into()));
    });
}

fn preview(app: &mut App) {
    let Some(project_id) = project(app) else {
        return;
    };
    let state = state(app);
    let path = state.path.text.trim().to_owned();
    if path.is_empty() || state.importing {
        return;
    }
    state.reset();
    let selection = PreviewSession {
        project_id,
        source: SOURCES[state.source].0,
        path,
    };
    review(app, selection);
}

fn review(app: &mut App, selection: PreviewSession) {
    let Some(ticket) = state(app).gate.begin() else {
        return;
    };
    let project = selection.project_id.clone();
    app.load(
        SESSION_PREVIEW,
        selection.clone(),
        Some(&project),
        move |app, result: Outcome<Preview>| {
            let state = state(app);
            if state.gate.finish(ticket).is_none() {
                return;
            }
            // It may land below what's in view.
            match result {
                Ok(preview) => {
                    let messages = count(preview.messages.len(), "message", "messages");
                    state.review = Some(Review { selection, preview });
                    app.say.push(format!("Preview ready: {messages}"));
                    app.reveal = Some("import-summary".into());
                }
                Err(failure) => {
                    state.failure = Some(failure);
                    app.reveal = Some("import-failure".into());
                }
            }
        },
    );
}

fn import(app: &mut App) {
    let state = state(app);
    let Some(review) = &state.review else { return };
    if !state.confirmed || state.importing {
        return;
    }
    let selection = review.selection.clone();
    let project = selection.project_id.clone();
    let input = ImportSession {
        request_id: fresh_id(),
        project_id: selection.project_id.clone(),
        source: selection.source,
        path: selection.path.clone(),
        preview_digest: review.preview.origin.preview_digest.clone(),
        confirm_shared: state.confirmed,
    };
    state.importing = true;
    state.failure = None;
    app.send(
        SESSION_IMPORT,
        input,
        Some(&project),
        "Import a session",
        move |app, result: Outcome<SessionImported>| {
            let state = self::state(app);
            state.importing = false;
            match result {
                Ok(done) => {
                    state.reset();
                    state.path.clear();
                    app.notify(if done.existing {
                        "This session was already imported"
                    } else {
                        "Session imported"
                    });
                    // Don't pull the person away from somewhere else.
                    if app.route == Route::Settings(Section::Import) {
                        app.open_thread(done.thread_id);
                        app.follow = Some(("composer-text".into(), &[]));
                    }
                }
                Err(failure) if failure.is("stale_preview") => {
                    // What was approved no longer exists. Show the new text
                    // and ask again.
                    state.reset();
                    state.changed = true;
                    self::review(app, selection);
                    app.pass("import-approve", "import-preview");
                }
                Err(failure) => {
                    state.failure = Some(failure);
                    // It lands right above the button.
                    app.keep = Some("import-approve");
                }
            }
        },
    );
}

/// An earlier import of the same session, if this device lists it.
fn earlier<'a>(app: &'a App, review: &Review) -> Option<(&'a str, bool)> {
    let origin = &review.preview.origin;
    app.shared.threads.iter().find_map(|thread| {
        let Some(Kept::Known(imported)) = &thread.imported else {
            return None;
        };
        (imported.fingerprint == origin.fingerprint).then(|| {
            let same = imported.preview_digest == origin.preview_digest;
            (thread.thread_id.as_str(), same)
        })
    })
}

// Views

pub(super) fn view(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.devices.import;
    if !app.allows(SESSION_PREVIEW, None) || !app.allows(SESSION_IMPORT, None) {
        return ui::empty(
            k,
            "Only the owner can import sessions",
            "This connection doesn’t have the server’s owner access. Connect with the owner token to import.",
        );
    }
    let mut page = col().w_full().gap(20.0).child(ui::heading(
        k,
        "Import a session",
        "Copy the text of a Codex or Claude Code session into a read-only conversation. This \
         copies history only. It doesn’t resume the original session, and you can’t reply to or \
         branch from the copy.",
    ));
    if let Some(unread) = sidebar::projects_unread(app, k) {
        return page.child(unread);
    }
    if choices(app).is_empty() {
        return page.child(
            Callout::info()
                .wrap_anywhere()
                .title("Add a trusted project first")
                .description(
                    "A session belongs to the project folder it ran in. Add that folder as a \
                     trusted project, then come back.",
                )
                .child(row().key("import-projects-row").py(4.0).child(ui::button(
                    k,
                    "import-projects",
                    "Open projects",
                    ButtonVariant::Neutral,
                    true,
                    |app, _| app.open_settings(Section::Projects),
                )))
                .build(k),
        );
    }
    page = page.child(form(app, k, layer));
    if state.changed {
        page = page.child(
            Callout::warning()
                .wrap_anywhere()
                .says(
                    "The session changed since you reviewed it",
                    "Nothing was imported. Review the latest text, then import again.",
                )
                .build(k)
                .key("import-changed")
                .role("status"),
        );
    }
    if state.gate.busy() {
        return page.child(ui::loading(k, "Reading the session"));
    }
    if let Some(review) = &state.review {
        return page.child(reviewed(app, review, k));
    }
    page.children(
        (state.failure.as_ref()).map(|failure| refused(app, failure, k).key("import-failure")),
    )
}

fn form(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.devices.import;
    let source = SegmentedControl::new(&SOURCES.map(|(_, name)| name), Some(state.source))
        .label("Session type")
        .aria_disabled(state.importing)
        .on_pick(|app: &mut App, index: usize, _: &mut Tx| {
            let state = self::state(app);
            if index != state.source && index < SOURCES.len() && !state.importing {
                state.source = index;
                state.path.clear();
                state.reset();
            }
        })
        .build(k)
        .key("import-source");
    let choices = choices(app);
    let options = choices
        .iter()
        .map(|(id, name, path)| SelectOption::new(*id, *name).detail(*path));
    let chosen = project(app);
    let picker = Select::options("import-project", options)
        .marked(k)
        .appearance(SelectAppearance::Field)
        .fill()
        .label("Project")
        .placeholder("Choose a project")
        .current(chosen.as_deref())
        .disabled(state.importing)
        .open_state(&state.projects, |app: &mut App| {
            &mut self::state(app).projects
        })
        .on_choose(|app: &mut App, id, _| {
            let state = self::state(app);
            state.project = Some(id.to_owned());
            state.reset();
        })
        .build(k, layer);
    let (folder, example) = if state.source == 0 {
        ("~/.codex/sessions", "2026/01/02/rollout-example.jsonl")
    } else {
        ("~/.claude/projects", "project-folder/session.jsonl")
    };
    let path = TextInput::new(&state.path)
        .label("Session file")
        .placeholder(example)
        .spellcheck(false)
        .width(None)
        .disabled(state.importing)
        .on_edit(|app: &mut App| &mut self::state(app).path)
        .on_change(|app: &mut App, _: &mut Tx| self::state(app).reset())
        .on_submit(|app: &mut App, _: &mut Tx| preview(app))
        .build(k)
        .key("import-path")
        .grow(1.0)
        .shrink()
        .min_w(0.0);
    let archived = if state.source == 0 {
        " Archived sessions work too, with their full path."
    } else {
        ""
    };
    let ready = chosen.is_some() && !state.path.text.trim().is_empty() && !state.importing;
    ui::card(k)
        .key("import-form")
        .child(ui::field(k, "Session type", source))
        .child(ui::field(k, "Project", picker))
        .child(ui::field(
            k,
            "Session file",
            col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(path)
                        .child(ui::button(
                            k,
                            "import-choose",
                            "Choose file…",
                            ButtonVariant::Neutral,
                            !state.importing,
                            choose,
                        )),
                )
                .child(ui::note(
                    k,
                    &format!(
                        "One .jsonl file you own in {folder}, up to 16 MB, from a session that ran \
                         in this project’s folder.{archived}"
                    ),
                )),
        ))
        .child(row().key("import-preview-row").child(ui::button(
            k,
            "import-preview",
            if state.review.is_some() {
                "Preview again"
            } else {
                "Preview"
            },
            if state.review.is_some() {
                ButtonVariant::Neutral
            } else {
                ButtonVariant::Contrast
            },
            ready && !state.gate.busy(),
            |app, tx| {
                preview(app);
                tx.focus_when_shown("import-preview", tx.by_keys());
            },
        )))
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

fn reviewed(app: &App, review: &Review, k: &Kit) -> El {
    let state = &app.features.devices.import;
    let messages = &review.preview.messages;
    let role = |role: &str| messages.iter().filter(|m| m.role == role).count();
    let mut counts = format!(
        "{}  ·  {}  ·  {}",
        count(messages.len(), "message", "messages"),
        count(role("user"), "prompt", "prompts"),
        count(role("assistant"), "reply", "replies"),
    );
    let hidden = review.preview.redacted_messages as usize;
    if hidden > 0 {
        counts = format!("{counts}  ·  {hidden} hidden");
    }
    let mut page = col()
        .key("import-review")
        .role("group")
        .label("Preview")
        .w_full()
        .gap(12.0)
        .child(
            col()
                .key("import-summary")
                .w_full()
                .gap(4.0)
                .child(text("Preview").font(k.ty.body_medium).color(k.c.text_base))
                .child(ui::note(k, &counts))
                .child(ui::note(
                    k,
                    "Left out: tool activity, reasoning, images and attachments, system text, \
                     account details and file locations.",
                )),
        );
    if let Some((thread, same)) = earlier(app, review) {
        let thread = thread.to_owned();
        let (title, words) = if same {
            (
                "Already imported",
                "Importing it again opens the same conversation.",
            )
        } else {
            (
                "An earlier version is already imported",
                "The server keeps that copy and won’t replace it with this one.",
            )
        };
        page = page.child(
            Callout::info()
                .wrap_anywhere()
                .title(title)
                .description(words)
                .child(row().key("import-earlier-row").py(4.0).child(ui::button(
                    k,
                    "import-earlier",
                    "Open it",
                    ButtonVariant::Neutral,
                    true,
                    move |app, _| app.visit(thread.clone()),
                )))
                .build(k)
                .key("import-earlier-note"),
        );
    }
    if hidden > 0 {
        let words = if hidden == 1 {
            "1 message looked sensitive and won’t be copied".to_owned()
        } else {
            format!("{hidden} messages looked sensitive and won’t be copied")
        };
        page = page.child(
            Callout::warning()
                .wrap_anywhere()
                .title(words)
                .description("The check can miss things. Read the rest before you import.")
                .build(k)
                .key("import-hidden"),
        );
    }
    // Next to the button that caused it, not past the end of a long page.
    page.child(transcript(state, messages, k))
        .children(state.failure.as_ref().map(|f| refused(app, f, k)))
        .child(approve(app, k))
}

fn transcript(state: &State, messages: &[Message], k: &Kit) -> El {
    let pages = messages.len().div_ceil(PAGE).max(1);
    let page = state.page.min(pages - 1);
    let first = page * PAGE;
    let mut list = col()
        .key("import-messages")
        .role("list")
        .label("Messages")
        .w_full()
        .radius(k.radius.md)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak);
    for (index, message) in messages.iter().enumerate().skip(first).take(PAGE) {
        if index > first {
            list = list.child(col().w_full().h(1.0).fill(k.c.border_weak));
        }
        list = list.child(line(state, index, message, k));
    }
    if pages == 1 {
        return list;
    }
    let last = (first + PAGE).min(messages.len());
    let pager = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(format!("{}–{last} of {}", first + 1, messages.len()))
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .grow(1.0),
        )
        .child(ui::button(
            k,
            "import-previous",
            "Previous",
            ButtonVariant::Neutral,
            page > 0,
            move |app, _| {
                turn(app, page.saturating_sub(1));
            },
        ))
        .child(ui::button(
            k,
            "import-next",
            "Next",
            ButtonVariant::Neutral,
            page + 1 < pages,
            move |app, _| {
                turn(app, page + 1);
            },
        ));
    let pager = pager.key("import-pager");
    col().w_full().gap(8.0).child(list).child(pager)
}

/// Show another page. Its messages may be longer or shorter, and the button
/// that turns it stays in view.
fn turn(app: &mut App, page: usize) {
    let state = state(app);
    state.page = page;
    let total = state
        .review
        .as_ref()
        .map_or(0, |r| r.preview.messages.len());
    let first = page * PAGE;
    let last = (first + PAGE).min(total);
    app.say
        .push(format!("Messages {} to {last} of {total}", first + 1));
    app.keep = Some("import-pager");
}

fn line(state: &State, index: usize, message: &Message, k: &Kit) -> El {
    let who = match message.role.as_str() {
        "user" => "You",
        "assistant" => "Agent",
        other => other,
    };
    // Bracketed stand-ins are the server's own words, not the session's.
    let omitted = matches!(
        message.text.as_str(),
        "[Sensitive message omitted]" | "[Non-text input omitted]"
    );
    let cut = (state.whole != Some(index))
        .then(|| message.text.char_indices().nth(LONG))
        .flatten();
    let words = match cut {
        Some((end, _)) => format!("{}…", &message.text[..end]),
        None => message.text.clone(),
    };
    let mut line = col()
        .key(format!("import-message-{index}"))
        .role("listitem")
        .w_full()
        .padding(14.0)
        .gap(4.0)
        .child(
            text(ui::visible(who))
                .font(k.ty.small_medium)
                .color(k.c.text_muted),
        )
        .child(
            text(ui::exact(&words))
                .font(k.ty.ui)
                .color(if omitted {
                    k.c.text_muted
                } else {
                    k.c.text_base
                })
                .w_full()
                .wrap_anywhere()
                .selectable(true),
        );
    let whole = state.whole == Some(index);
    if cut.is_some() || whole {
        line = line.child(row().child(ui::button(
            k,
            &format!("import-whole-{index}"),
            if whole {
                "Show less of this message"
            } else {
                "Show all of this message"
            },
            ButtonVariant::Ghost,
            true,
            move |app, _| {
                self::state(app).whole = (!whole).then_some(index);
                // Showing all of it leaves its start in view, to be read.
                if whole {
                    app.keep = Some("import-messages");
                }
            },
        )));
    }
    line
}

fn approve(app: &App, k: &Kit) -> El {
    let state = &app.features.devices.import;
    ui::card(k)
        .key("import-approve")
        .child(
            Checkbox::new(state.confirmed)
                .label("I’ve read this text and it’s fine to share")
                .description("Every paired device gets a copy, including ones you pair later.")
                .wrap()
                .disabled(state.importing)
                .on_toggle(|app: &mut App| {
                    let state = self::state(app);
                    state.confirmed = !state.confirmed;
                })
                .build(k)
                .key("import-confirm"),
        )
        .child(row().key("import-send-row").child(ui::button(
            k,
            "import-send",
            if state.importing {
                "Importing…"
            } else {
                "Import history"
            },
            ButtonVariant::Contrast,
            state.confirmed && !state.importing,
            |app, _| import(app),
        )))
}

fn refused(app: &App, failure: &Failure, k: &Kit) -> El {
    let (title, words) = match failure.code() {
        Some("session_changed") => (
            "An earlier version is already imported",
            "The server won’t overwrite that conversation with newer text. Nothing changed.",
        ),
        Some("project_mismatch") => (
            "This session isn’t from that project",
            "Choose the project whose folder the session ran in. If you moved the folder, it \
             can’t be matched.",
        ),
        Some("untrusted") => (
            "This project isn’t trusted here",
            "Trust its folder in Projects, then preview again.",
        ),
        _ => return ui::failure(k, failure),
    };
    let earlier = app.features.devices.import.review.as_ref();
    let known = earlier.is_some_and(|review| self::earlier(app, review).is_some());
    let mut words = words.to_owned();
    if known && failure.is("session_changed") {
        words.push_str(" You can open the earlier copy above.");
    }
    Callout::danger()
        .wrap_anywhere()
        .says(title, words)
        .build(k)
        .role("alert")
}
