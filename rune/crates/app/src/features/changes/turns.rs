//! What one turn of the conversation changed, from the server's saved review.
//! Later edits aren't part of it.

use super::{
    patch::{self, Files},
    restore::{self, Restore},
    words,
};
use crate::ui::Marked as _;
use crate::{
    App,
    features::composer::access_name,
    ui::{self, Says as _},
};
use lil_rune_core::{
    Failure, Gate,
    model::{Activity, Open, Snapshot, Thread},
    protocol::{Access, Patch, Review, Status, ThreadQuery, methods},
};
use rune::{El, Tx, col, row, text};
use rune_kit::{Callout, ControlSize, Kit, Select, SelectAppearance, SelectOption, SelectState};

const PAGE: usize = 20;
/// The menu entry that loads another page. Turn IDs never look like this.
const EARLIER: &str = "\u{0}earlier";

struct Turn {
    id: String,
    number: u64,
    prompt: String,
    status: Open<Status>,
    access: Open<Access>,
}

/// Everything about a saved review except its files.
struct Saved {
    turn: String,
    available: bool,
    omitted: bool,
    preexisting: Vec<String>,
}

#[derive(Default)]
pub(super) struct Turns {
    gate: Gate,
    /// For earlier pages, which a refresh must not replace.
    earlier: Gate,
    /// Newest first.
    turns: Vec<Turn>,
    before: Option<u64>,
    loaded: bool,
    failure: Option<Failure>,
    /// `None` follows the latest turn.
    picked: Option<String>,
    menu: SelectState,
    patch_gate: Gate,
    saved: Option<Saved>,
    patch_failure: Option<Failure>,
    pub(super) files: Files,
    /// `None` until someone folds or unfolds the list.
    folded: Option<bool>,
    /// Whether the list starts folded. Decided once for a turn, so that it
    /// doesn't fold under someone who is in it.
    brief: bool,
    pub(super) restore: Option<Restore>,
}

impl Turns {
    /// Empty, for another conversation, ignoring reads still under way.
    pub fn next(&self) -> Self {
        let mut next = Self {
            gate: self.gate.clone(),
            earlier: self.earlier.clone(),
            patch_gate: self.patch_gate.clone(),
            ..Self::default()
        };
        next.gate.reset();
        next.earlier.reset();
        next.patch_gate.reset();
        next
    }

    /// The saved review, if it's this turn's.
    fn review(&self, turn: &str) -> Option<&Saved> {
        self.saved.as_ref().filter(|saved| saved.turn == turn)
    }

    fn turn(&self) -> Option<&Turn> {
        match &self.picked {
            Some(id) => self.turns.iter().find(|turn| turn.id == *id),
            None => self.turns.first(),
        }
    }
}

fn turns(app: &mut App) -> &mut Turns {
    &mut app.features.changes.turns
}

/// A project hint says something changed somewhere in it. The panel's own
/// watch on the conversation catches a new or finished turn, so only a full
/// refresh reads the turns again.
pub(super) fn refresh(app: &mut App, everything: bool) {
    restore::settled_elsewhere(app);
    if everything || !turns(app).loaded {
        load(app, None);
    }
}

fn load(app: &mut App, before: Option<u64>) {
    let Some(thread) = app.thread() else {
        return;
    };
    let (thread, project) = (thread.thread_id.clone(), thread.project_id.clone());
    let state = turns(app);
    // A refresh must not swallow a request for earlier turns.
    let gate = match before {
        Some(_) => &mut state.earlier,
        None => &mut state.gate,
    };
    let Some(ticket) = gate.begin() else {
        return;
    };
    let query = ThreadQuery {
        thread_id: thread,
        before,
        limit: Some(PAGE),
    };
    app.load(
        methods::THREAD_READ,
        query,
        project.as_deref(),
        move |app, result| {
            let state = turns(app);
            let gate = match before {
                Some(_) => &mut state.earlier,
                None => &mut state.gate,
            };
            let Some(again) = gate.finish(ticket) else {
                return;
            };
            match result {
                // The list may have started over meanwhile. Join only the page
                // this one continues.
                Ok(_) if before.is_some() && state.before != before => return,
                Ok(page) => {
                    state.failure = None;
                    accept(state, page, before.is_some());
                }
                Err(failure) => state.failure = Some(failure),
            }
            state.loaded = true;
            if again && before.is_none() {
                load(app, None);
            } else {
                load_patch(app);
            }
        },
    );
}

fn accept(state: &mut Turns, page: Snapshot, earlier: bool) {
    let mut turns: Vec<Turn> = page
        .turns
        .into_iter()
        .map(|turn| {
            let asked = |item: &&lil_rune_core::model::Item| {
                item.turn_id == turn.turn_id && item.role == "user"
            };
            let prompt = page.items.iter().find(asked).map(|item| item.text.as_str());
            Turn {
                prompt: words::brief(prompt.unwrap_or_default(), 60),
                id: turn.turn_id,
                number: turn.number,
                status: turn.status,
                access: turn.access,
            }
        })
        .collect();
    turns.sort_by_key(|turn| std::cmp::Reverse(turn.number));
    let oldest = turns.last().map(|turn| turn.number);
    if earlier {
        state
            .turns
            .retain(|old| turns.iter().all(|new| new.id != old.id));
        state.turns.extend(turns);
        state.before = page.before;
    } else {
        // Keep earlier pages the person already asked for, unless so many turns
        // came since that some between them would be missing.
        let kept = std::mem::take(&mut state.turns);
        let joins = kept
            .first()
            .is_some_and(|newest| oldest.is_some_and(|oldest| newest.number + 1 >= oldest));
        let more = kept
            .into_iter()
            .filter(|old| joins && oldest.is_some_and(|oldest| old.number < oldest));
        turns.extend(more);
        if turns.last().map(|turn| turn.number) == oldest {
            state.before = page.before;
        }
        state.turns = turns;
    }
    state
        .turns
        .sort_by_key(|turn| std::cmp::Reverse(turn.number));
}

/// Read the selected turn's review unless it's already here. A finished
/// turn's review never changes.
fn load_patch(app: &mut App) {
    let generation = app.features.changes.generation;
    let Some(thread) = app.thread() else {
        return;
    };
    let (thread, project) = (thread.thread_id.clone(), thread.project_id.clone());
    let state = turns(app);
    let Some(turn) = state.turn() else {
        return;
    };
    if turn.status.activity() != Activity::Finished || state.review(&turn.id).is_some() {
        return;
    }
    let id = turn.id.clone();
    let Some(ticket) = state.patch_gate.begin() else {
        return;
    };
    state.patch_failure = None;
    let query = Review {
        thread_id: thread,
        turn_id: Some(id.clone()),
    };
    app.read(
        methods::CHANGES_DIFF,
        query,
        project.as_deref(),
        move |app, result| {
            // Parsing a long patch would hold up the window.
            let work = async move {
                result.map(|mut patch: Patch| {
                    let files = patch::changes(std::mem::take(&mut patch.files));
                    (patch, files)
                })
            };
            app.link.run(work, move |app, result| {
                if app.features.changes.generation != generation {
                    return;
                }
                let small = app.height.get() < 640.0;
                let state = turns(app);
                let Some(again) = state.patch_gate.finish(ticket) else {
                    return;
                };
                match result {
                    Ok((patch, files)) => {
                        state.files = Files::new(files);
                        // A long list would leave a small window no room for
                        // the diff.
                        if state.saved.as_ref().is_none_or(|s| s.turn != patch.turn_id) {
                            state.brief = small && state.files.entries.len() > 3;
                        }
                        state.saved = Some(Saved {
                            turn: patch.turn_id,
                            available: patch.available,
                            omitted: patch.omitted,
                            preexisting: patch.preexisting,
                        });
                    }
                    Err(failure) => state.patch_failure = Some(failure),
                }
                if again {
                    load_patch(app);
                }
            });
        },
    );
}

fn pick(app: &mut App, id: &str) {
    let state = turns(app);
    if id == EARLIER {
        if let Some(before) = state.before {
            load(app, Some(before));
        }
        return;
    }
    let latest = state.turns.first().is_some_and(|turn| turn.id == id);
    state.picked = (!latest).then(|| id.to_owned());
    state.patch_gate.reset();
    state.saved = None;
    state.patch_failure = None;
    state.files = Files::default();
    load_patch(app);
}

pub(super) fn view(app: &App, thread: &Thread, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.changes.turns;
    if state.restore.is_some() {
        return restore::view(app, k);
    }
    if state.turns.is_empty() {
        return match &state.failure {
            Some(failure) => col()
                .padding(12.0)
                .gap(12.0)
                .child(words::trouble(k, failure))
                .child(ui::button(
                    k,
                    "turns-retry",
                    "Try again",
                    Default::default(),
                    true,
                    |app, _| {
                        app.pass("turns-retry", "turn-trigger");
                        load(app, None);
                    },
                )),
            None if state.loaded => ui::empty(k, "No turns yet", "Changes appear after a turn."),
            None => ui::loading(k, "Loading turns"),
        };
    }
    let turn = state.turn();
    let mut page = col().w_full().h_full().child(picker(state, k, layer));
    let failure = state.failure.as_ref();
    if let Some(failure) = failure.filter(|failure| !app.bannered(failure)) {
        page = page.child(
            col()
                .key("trouble")
                .px(12.0)
                .pb(8.0)
                .child(words::trouble(k, failure)),
        );
    }
    let Some(turn) = turn else {
        return page.child(ui::empty(k, "Turn not found", "Choose another turn."));
    };
    let body = match turn.status.activity() {
        Activity::Active => ui::empty(
            k,
            "Still working",
            "This turn’s changes appear when it finishes. The working tree shows edits as they happen.",
        ),
        Activity::Unknown => ui::empty(
            k,
            "Status not recognized",
            "This app can’t tell whether the turn finished, so its changes aren’t shown. Update the app to see them.",
        ),
        Activity::Finished => match (state.review(&turn.id), &state.patch_failure) {
            (Some(saved), _) => finished(app, thread, state, saved, k),
            (None, Some(failure)) if failure.is("not_found") => ui::empty(
                k,
                "No saved changes",
                "The server has no review for this turn.",
            ),
            (None, Some(failure)) => col()
                .padding(12.0)
                .gap(12.0)
                .child(words::trouble(k, failure))
                .child(ui::button(
                    k,
                    "patch-retry",
                    "Try again",
                    Default::default(),
                    true,
                    |app, _| {
                        app.pass("patch-retry", "turn-trigger");
                        load_patch(app);
                    },
                )),
            (None, None) => ui::loading(k, "Loading changes"),
        },
    };
    page.child(body.key("turn-body").w_full().grow(1.0).shrink().min_h(0.0))
}

fn picker(state: &Turns, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut options: Vec<SelectOption> = state
        .turns
        .iter()
        .map(|turn| {
            let mut label = format!("Turn {}", turn.number);
            if !turn.prompt.is_empty() {
                label.push_str(&format!(" · {}", turn.prompt));
            }
            SelectOption::new(turn.id.clone(), label)
        })
        .collect();
    if state.before.is_some() {
        options.push(SelectOption::new(EARLIER, "Earlier turns…"));
    }
    let current = state.turn().map(|turn| turn.id.as_str());
    let select = Select::options("turn", options)
        .marked(k)
        .label("Turn")
        .appearance(SelectAppearance::Field)
        .control_size(ControlSize::Regular)
        .fill()
        .max_height(320.0)
        .current(current)
        .open_state(&state.menu, |app: &mut App| {
            &mut app.features.changes.turns.menu
        })
        .on_choose(|app: &mut App, id: &str, _: &mut Tx| pick(app, id))
        .build(k, layer);
    let mut bar = row()
        .w_full()
        .px(10.0)
        .pb(8.0)
        .gap(8.0)
        .items_center()
        .child(select.grow(1.0).shrink().min_w(0.0));
    if let Some(turn) = state.turn() {
        let (words, color) = ui::status(k, &turn.status);
        bar = bar.child(text(words).font(k.ty.small).color(color));
    }
    bar
}

fn finished(app: &App, thread: &Thread, state: &Turns, saved: &Saved, k: &Kit) -> El {
    let turn = state.turns.iter().find(|turn| turn.id == saved.turn);
    if !saved.available && turn.is_some_and(|turn| turn.access == Open::Known(Access::None)) {
        return ui::empty(
            k,
            "No changes to compare",
            "The agent had no access to project files in this turn, so the server didn’t look for changes.",
        );
    }
    if !saved.available {
        return ui::empty(
            k,
            "Changes weren’t recorded",
            "The server couldn’t compare the files before and after this turn. That happens when the folder isn’t a Git repository, when a commit or branch switch happened during the turn, when too much changed, or when only files with private names did, such as .env.",
        );
    }
    let files = &state.files;
    let mut page = col().w_full().h_full();
    if saved.omitted {
        page = page.child(
            col().key("omitted").px(12.0).pb(8.0).child(
                Callout::warning().wrap_anywhere()
                    .says("Some changes aren’t listed", "Private or unsupported files changed too. Their names are left out on purpose.")
                    .build(k),
            ),
        );
    }
    if files.entries.is_empty() {
        let detail = if saved.omitted {
            "Every change was in a file that isn’t shown.".into()
        } else {
            format!(
                "No listed file changed during this turn. {}",
                words::UNLISTED
            )
        };
        return page.child(ui::empty(k, "No changes to show", &detail).grow(1.0));
    }
    if files.shortened() {
        page = page.child(
            col().key("shortened").px(12.0).pb(8.0).child(
                Callout::warning()
                    .wrap_anywhere()
                    .says(
                        "There may be more changed files",
                        "The server limits how much it lists for one turn. Check the working tree before you rely on this.",
                    )
                    .build(k),
            ),
        );
    }
    let mut about = format!(
        "What changed during this turn. Later edits aren’t included. {}",
        words::UNLISTED
    );
    if let Some(turn) = state.turn().filter(|turn| turn.id == saved.turn) {
        let access = match &turn.access {
            Open::Known(access) => access_name(*access).to_owned(),
            Open::Unknown(other) => {
                format!("“{}”, which this app doesn’t know", ui::visible(other))
            }
        };
        about.push_str(&format!(" The agent’s access was {access}."));
        // Say why files that could be put back here before can't be now.
        if turn.access == Open::Known(Access::Edit)
            && matches!(thread.access, Open::Known(Access::None | Access::Read))
            && thread.imported.is_none()
            && app.owns(thread)
        {
            about.push_str(" The conversation has less access now, so files can’t be restored. Reply once with “Edit and run” to allow it again.");
        }
    }
    page = page.child(
        text(about)
            .key("about")
            .font(k.ty.small)
            .color(k.c.text_muted)
            .w_full()
            .px(12.0)
            .pb(6.0)
            .wrap(),
    );
    let folded = state.folded.unwrap_or(state.brief);
    page = page.child(patch::summary(
        k,
        "turn-files",
        files,
        !folded,
        move |app, _| turns(app).folded = Some(!folded),
    ));
    if !folded {
        let before = saved.preexisting.clone();
        page = page.child(
            patch::list(
                k,
                "turn-file",
                files,
                move |entry| {
                    before
                        .contains(&entry.path)
                        .then_some("edited before this turn")
                },
                |app, index, tx| turns(app).files.show(index, tx),
            )
            .pb(6.0),
        );
    }
    let turn = state
        .turn()
        .filter(|turn| turn.id == saved.turn && turn.access == Open::Known(Access::Edit))
        .map(|turn| turn.id.clone())
        .filter(|_| restore::possible(app, thread));
    page.child(
        patch::diff(
            app,
            k,
            "turn-diff",
            |app| &app.features.changes.turns.files,
            |app| &mut app.features.changes.turns.files,
            move |_, k, entry| {
                let Some(turn) = turn.clone().filter(|_| !entry.withheld && !entry.cut) else {
                    return vec![];
                };
                let path = entry.path.clone();
                vec![ui::icon_button(
                    k,
                    "restore",
                    &restore::ICON,
                    &format!("Restore {}", entry.name()),
                    move |app: &mut App, tx: &mut Tx| {
                        restore::open(app, turn.clone(), path.clone());
                        tx.focus_when_shown("restore-back", tx.by_keys());
                    },
                )]
            },
        )
        .grow(1.0)
        .shrink()
        .min_h(0.0),
    )
}

#[cfg(test)]
impl Turns {
    pub fn idle(&self) -> bool {
        self.loaded && !self.gate.busy()
    }

    pub fn pretend_unknown(&mut self, status: &str) {
        for turn in &mut self.turns {
            turn.status = Open::Unknown(status.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pane, testing::Ui};
    use lil_rune_core::model;
    use serde_json::{Value, json};

    #[test]
    fn a_failed_read_never_shows_the_last_turns_files() {
        let mut ui = Ui::start();
        let project = ui.project("sample");
        let made = ui.call(
            "thread.start",
            json!({"requestId": "a", "projectId": project, "agent": "fake", "access": "edit",
                "prompt": "wait", "location": {"kind": "local"}}),
        );
        let thread = made["threadId"].as_str().unwrap().to_owned();
        let wait = |ui: &Ui, status: &str| -> Value {
            for _ in 0..500 {
                let now = ui.call("thread.read", json!({"threadId": thread}));
                let begun = now["items"].as_array().unwrap().len() > 1;
                if now["thread"]["status"] == status && begun {
                    return now;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("never {status}");
        };
        let now = wait(&ui, "running");
        let path = std::path::Path::new(now["thread"]["path"].as_str().unwrap());
        std::fs::write(path.join("first.txt"), "one\n").unwrap();
        let turn = &now["thread"]["turnId"];
        ui.call(
            "turn.cancel",
            json!({"requestId": "b", "threadId": thread, "turnId": turn}),
        );
        wait(&ui, "cancelled");
        ui.until("the conversation", |app| app.shared.threads.len() == 1);
        let id = thread.clone();
        ui.act(move |app| {
            app.open_thread(id);
            app.show_pane(Pane::Changes);
        });
        ui.until_says("first.txt");
        // The second turn finishes, and its review can't be read.
        ui.hold();
        ui.call(
            "turn.start",
            json!({"requestId": "c", "threadId": thread, "prompt": "talk"}),
        );
        let page = wait(&ui, "completed");
        ui.act(move |app| {
            accept(turns(app), model::read(&page).unwrap(), false);
            let api = app.api.take();
            load_patch(app);
            app.api = api;
        });
        ui.until("the failure", |app| {
            app.features.changes.turns.patch_failure.is_some()
        });
        assert!(!ui.tree().contains("first.txt"), "that was the first turn");
        assert!(ui.shows("button", "Try again"));
    }

    /// What the page says of a turn in which `file` was rewritten. It was there
    /// before, and `ignored` puts it in .gitignore first.
    fn unlisted(file: &str, ignored: bool, also: Option<&str>) -> String {
        let mut ui = Ui::start();
        let project = ui.project("sample");
        let list = ui.call("project.list", json!({}));
        let all = list["projects"].as_array().unwrap();
        let found = all
            .iter()
            .find(|p| p["projectId"] == project.as_str())
            .unwrap();
        let folder = std::path::PathBuf::from(found["path"].as_str().unwrap());
        std::fs::write(folder.join(file), "KEY=before\n").unwrap();
        if ignored {
            std::fs::write(folder.join(".gitignore"), format!("{file}\n")).unwrap();
        }
        let made = ui.call(
            "thread.start",
            json!({"requestId": "a", "projectId": project, "agent": "fake", "access": "edit",
                "prompt": "wait", "location": {"kind": "local"}}),
        );
        let thread = made["threadId"].as_str().unwrap().to_owned();
        let wait = |ui: &Ui, status: &str| -> Value {
            for _ in 0..500 {
                let now = ui.call("thread.read", json!({"threadId": thread}));
                let begun = now["items"].as_array().unwrap().len() > 1;
                if now["thread"]["status"] == status && begun {
                    return now;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("never {status}");
        };
        let now = wait(&ui, "running");
        std::fs::write(folder.join(file), "KEY=changed by the agent\n").unwrap();
        if let Some(also) = also {
            std::fs::write(folder.join(also), "one\n").unwrap();
        }
        let turn = now["thread"]["turnId"].clone();
        ui.call(
            "turn.cancel",
            json!({"requestId": "b", "threadId": thread, "turnId": turn}),
        );
        wait(&ui, "cancelled");
        ui.until("the conversation", |app| app.shared.threads.len() == 1);
        let id = thread.clone();
        ui.act(move |app| {
            app.open_thread(id);
            app.show_pane(Pane::Changes);
        });
        ui.until("the review", |app| {
            app.features.changes.turns.saved.is_some()
        });
        ui.tree()
    }

    #[test]
    fn a_turn_that_changed_an_unlisted_file_isnt_called_unchanged() {
        let mut wrong = vec![];
        for (file, ignored, also) in [
            (".env", true, None),
            (".env", false, None),
            ("local.db", true, None),
            (".env", false, Some("main.rs")),
        ] {
            let tree = unlisted(file, ignored, also);
            let claims = tree.contains("didn’t change any files");
            let warns = tree.contains("Some changes aren’t listed")
                || tree.contains("private names")
                || tree.contains("ignore");
            if claims || !warns {
                wrong.push((file, ignored, also));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}
