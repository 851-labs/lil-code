//! Read the whole staged patch, then commit exactly that. The page holds on
//! to the state it was opened with. If the checkout moves on, it says so and
//! waits for the person to look again.

use super::{
    patch::{self, Files},
    tree::{self, Intent, tree},
    typed, words, writes,
};
use crate::ui::Says as _;
use crate::{App, ui};
use lil_rune_core::{
    fresh_id,
    protocol::{GitCommit, GitCommitted, GitStatus, methods},
};
use rune::{El, Tx, col, row, text};
use rune_kit::{ButtonVariant, Callout, Divider, Kit, TextArea, TextInput};

const MESSAGE_BYTES: usize = 16 * 1024;
/// How much of a branch's name fits on the button.
const SHOWN: usize = 24;

pub(super) struct Review {
    /// The checkout exactly as shown on this page.
    status: GitStatus,
    files: Files,
    /// The patch is still being parsed.
    reading: bool,
}

/// Show the staged patch the panel last loaded.
pub(super) fn open(app: &mut App) {
    let generation = app.features.changes.generation;
    let Some(status) = tree(app).status.clone() else {
        return;
    };
    let state = status.state.clone();
    let (staged, files) = (status.staged_patch.clone(), status.files.clone());
    tree(app).review = Some(Review {
        status,
        files: Files::default(),
        reading: true,
    });
    let work = async move {
        patch::staged(&staged, |path| {
            let file = files.iter().find(|file| file.path == path);
            file.and_then(|file| file.index.clone())
                .unwrap_or_else(|| "M".into())
        })
    };
    app.link.run(work, move |app, parsed| {
        if app.features.changes.generation != generation {
            return;
        }
        if let Some(review) = tree(app)
            .review
            .as_mut()
            .filter(|review| review.status.state == state && review.reading)
        {
            review.files = Files::new(parsed);
            review.reading = false;
        }
    });
}

pub(super) fn commit(app: &mut App) {
    let state = tree(app);
    let same = match (&state.review, &state.status) {
        (Some(review), Some(now)) => review.status.state == now.state,
        _ => false,
    };
    let message = state.draft.message.text.trim().to_owned();
    let name = state.draft.name.text.trim().to_owned();
    let email = state.draft.email.text.trim().to_owned();
    if !same || problem(&message, &name, &email).is_some() {
        return;
    }
    let Some((place, status)) = tree::start(app) else {
        return;
    };
    let saved = &mut app.features.changes.prefs.saved;
    if (&saved.author_name, &saved.author_email) != (&name, &email) {
        saved.author_name.clone_from(&name);
        saved.author_email.clone_from(&email);
        super::prefs::save(app);
    }
    let request_id = fresh_id();
    let input = GitCommit {
        request_id: request_id.clone(),
        project_id: place.project.clone(),
        thread_id: place.thread.clone(),
        expected_state: status.state.clone(),
        message: message.clone(),
        author_name: name,
        author_email: email,
    };
    let label = format!("Commit “{}”", words::brief(&message, 50));
    let project = place.project.clone();
    writes::send(
        app,
        methods::GIT_COMMIT,
        input,
        &project,
        label,
        move |app, result: Result<GitCommitted, _>| {
            if let Ok(made) = &result {
                app.notify(format!("Committed {}", words::sha(&made.commit)));
                committed(app, &place, &message);
            }
            tree::wrote(
                app,
                &place,
                request_id,
                Intent::Commit,
                status,
                result.err(),
            );
        },
    );
}

/// The server has this message, so its form is done.
fn committed(app: &mut App, place: &super::Place, message: &str) {
    typed(app, place, |draft, _| draft.committed(message));
    if super::at(app, place) && tree(app).review.take().is_some() {
        app.follow = Some((
            "tree-refresh".into(),
            &["commit-form", "review-body", "recovery"],
        ));
    }
}

/// A commit whose first answer was lost.
pub(super) fn resumed(app: &mut App, item: &lil_rune_core::Prepared) {
    if item.method != methods::GIT_COMMIT.name() {
        return;
    }
    let Ok(input) = item.value() else { return };
    if let (Some(place), Some(message)) = (super::meant(&input), input["message"].as_str()) {
        committed(app, &place, message);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Message,
    Author,
}

/// What's missing from the form, if anything, and where.
fn problem(message: &str, name: &str, email: &str) -> Option<(Part, &'static str)> {
    if message.is_empty() {
        Some((Part::Message, "Write a commit message."))
    } else if message.len() > MESSAGE_BYTES {
        Some((
            Part::Message,
            "That message is too long. Keep it under 16 KB.",
        ))
    } else if name.is_empty() || email.is_empty() {
        Some((Part::Author, "Add the author’s name and email."))
    } else if message.contains('\0') {
        Some((
            Part::Message,
            "That message has a character Git can’t store. Type it again.",
        ))
    } else if [name, email].iter().any(|v| v.contains(['<', '>'])) {
        Some((
            Part::Author,
            "The name and email can’t contain angle brackets.",
        ))
    } else if [name, email].iter().any(|v| v.contains(char::is_control)) {
        Some((
            Part::Author,
            "The name or email has a hidden character. Type it again.",
        ))
    } else if [name, email].iter().any(|v| v.len() > 254) {
        Some((Part::Author, "That name or email is too long."))
    } else if !address(email) {
        Some((
            Part::Author,
            "Enter a full email address, like name@example.com.",
        ))
    } else {
        None
    }
}

/// What the server takes as an email address.
fn address(email: &str) -> bool {
    let parts = email.split_once('@');
    parts.is_some_and(|(user, host)| !user.is_empty() && !host.is_empty() && !host.contains('@'))
        && !email.contains(char::is_whitespace)
}

pub(super) fn view(app: &App, k: &Kit) -> El {
    let state = &app.features.changes.tree;
    let Some(review) = &state.review else {
        return col();
    };
    let now = state.status.as_ref();
    let moved = now.is_some_and(|now| now.state != review.status.state);
    let head = row()
        .w_full()
        .px(12.0)
        .pb(8.0)
        .gap(6.0)
        .items_center()
        .child(ui::icon_button(
            k,
            "review-back",
            &rune_kit::glyphs::CHEVRON_LEFT,
            "Back to files",
            |app: &mut App, tx: &mut Tx| {
                tree(app).review = None;
                tree(app).trouble = None;
                tx.focus_when_shown("review", tx.by_keys());
            },
        ))
        .child(
            text("Staged changes")
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .role("heading")
                .level(2),
        )
        .child(row().grow(1.0))
        .child({
            let (added, removed) = review.files.totals();
            patch::counts(k, added, removed)
        });
    // One notice for one change. A lost commit has its own to settle first.
    let stopped = state
        .trouble
        .as_ref()
        .is_some_and(|f| f.is("stale_git_state"));
    let outdated = moved && !state.busy && !state.checking();
    let trouble = state.trouble.as_ref().filter(|_| !(outdated && stopped));
    let mut notes = now.map_or_else(Vec::new, |now| tree::notes(app, state, trouble, now, k));
    if now.is_none()
        && let Some(failure) = state.read_failure()
    {
        notes.push(words::trouble(k, failure));
    }
    if outdated {
        notes.push(
            Callout::warning().wrap_anywhere()
.says("This isn’t the latest", if stopped {
                    "The checkout changed after you opened this, so nothing was committed. Your message is kept. Look at the latest changes, then commit again."
                } else {
                    "The checkout changed after you opened this. Your message is kept. Look at the latest changes before committing."
                })
                .child(row().key("review-latest-row").pt(6.0).child(ui::button(
                    k,
                    "review-latest",
                    "Show latest",
                    ButtonVariant::Neutral,
                    true,
                    |app, _| {
                        tree(app).trouble = None;
                        app.focus = Some("review-back".into());
                        open(app);
                    },
                )))
                .build(k)
                .role("alert"),
        );
    }
    notes.extend(words::hidden(k, "Your message", &state.draft.message.text));
    if let Some(branch) = &review.status.branch
        && words::brief(branch, SHOWN) != *branch
    {
        // The button has no room for all of it.
        notes.push(ui::note(k, &format!("Commits to {}", words::name(branch))).wrap_anywhere());
    }
    if review.status.truncated {
        notes.push(
            Callout::warning().wrap_anywhere()
                .title("Too much to show")
                .description("This isn’t the whole patch, so it can’t be committed here. Unstage some files, or commit in a terminal.")
                .build(k),
        );
    }
    let mut page = col().w_full().h_full().child(head);
    if !notes.is_empty() {
        // They give way to the patch and the button, which stay in sight.
        page = page.child(ui::overflowing(
            app,
            k,
            "review-notes",
            "Before you commit",
            (56.0, f32::INFINITY),
            tree::notices(notes),
        ));
    }
    let body = if review.reading {
        ui::loading(k, "Reading the patch")
    } else if review.files.entries.is_empty() {
        ui::empty(
            k,
            "Nothing staged",
            "Go back and stage the files to commit.",
        )
    } else {
        patch::diff(app, k, "staged-diff", shown, shown_mut, |_, _, _| vec![])
    };
    let small = app.height.get() < 640.0;
    let ready = !moved
        && !review.reading
        && !review.status.truncated
        && !review.files.entries.is_empty()
        && now.is_some()
        && tree::writable(app, state)
        && super::place(app)
            .is_some_and(|place| app.allows(methods::GIT_COMMIT, Some(&place.project)));
    page.child(
        body.key("review-body")
            .w_full()
            .grow(1.0)
            .shrink()
            .flex_basis(0.0)
            .min_h(if small { 72.0 } else { 140.0 }),
    )
    .child(Divider::horizontal().build(k).key("line"))
    .child(form(app, review, ready, k).key("commit-form"))
}

const PLAIN: &str = "Git hooks don’t run, and the commit isn’t signed.";

fn form(app: &App, review: &Review, ready: bool, k: &Kit) -> El {
    let state = &app.features.changes.tree;
    let draft = &state.draft;
    let problem = problem(
        draft.message.text.trim(),
        draft.name.text.trim(),
        draft.email.text.trim(),
    );
    // Drawn once, beside the button, and read with the field it's about.
    let told = |part: Part, control: El| match problem {
        Some((place, words)) if place == part => control.append_control_description(words),
        _ => control,
    };
    let action = match &review.status.branch {
        _ if state.busy => "Committing…".to_owned(),
        Some(branch) => format!("Commit to {}", words::brief(branch, SHOWN)),
        None => "Commit without a branch".into(),
    };
    let half = |field: El| field.grow(1.0).shrink().flex_basis(0.0).min_w(0.0);
    col()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .child(told(
            Part::Message,
            ui::area(
                TextArea::new(&draft.message)
                    .label("Commit message")
                    .placeholder("Commit message")
                    .width(None)
                    .auto_grow(2, if app.height.get() < 640.0 { 3 } else { 6 })
                    .return_inserts_newline(true)
                    .on_edit(|app: &mut App| &mut tree(app).draft.message)
                    .on_submit(move |app: &mut App, _: &mut Tx| {
                        if ready {
                            commit(app);
                        }
                    })
                    .build(k),
                "commit-message",
            ),
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(half(told(
                    Part::Author,
                    TextInput::new(&draft.name)
                        .label("Author name")
                        .placeholder("Author name")
                        .width(None)
                        .on_edit(|app: &mut App| &mut tree(app).draft.name)
                        .build(k)
                        .key("author-name"),
                )))
                .child(half(told(
                    Part::Author,
                    TextInput::new(&draft.email)
                        .label("Author email")
                        .placeholder("Author email")
                        .width(None)
                        .on_edit(|app: &mut App| &mut tree(app).draft.email)
                        .build(k)
                        .key("author-email"),
                ))),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    // The server commits by itself, so say what it leaves out.
                    text(problem.map_or(PLAIN, |(_, words)| words))
                        .font(k.ty.small)
                        .color(k.c.text_muted)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap_anywhere(),
                )
                .child(
                    ui::button(
                        k,
                        "commit",
                        &action,
                        ButtonVariant::Contrast,
                        ready && problem.is_none(),
                        |app, tx| {
                            // The button is off until this is answered.
                            tx.focus("commit-message", tx.by_keys());
                            commit(app);
                        },
                    )
                    .append_control_description(problem.map_or(PLAIN, |(_, words)| words)),
                ),
        )
}

fn shown(app: &App) -> &Files {
    let state = &app.features.changes;
    let review = state.tree.review.as_ref();
    review.map_or(&state.turns.files, |review| &review.files)
}

fn shown_mut(app: &mut App) -> &mut Files {
    let state = &mut app.features.changes;
    match &mut state.tree.review {
        Some(review) => &mut review.files,
        None => &mut state.turns.files,
    }
}

#[cfg(test)]
impl Review {
    pub fn busy(&self) -> bool {
        self.reading
    }

    pub fn entries(&self) -> &[patch::Entry] {
        &self.files.entries
    }

    pub fn wraps(&self) -> bool {
        self.files.diff.wrap()
    }

    pub fn line(&self, entry: usize, line: u32) -> Option<&str> {
        self.files.new_line(entry, line)
    }
}
