//! The checkout as it is now: branches, and staged, changed, untracked and
//! conflicted files. Every write carries the state on screen, so an edit
//! made elsewhere in the meantime stops it.

use super::{
    Place, access, at, patch, place,
    prefs::Saved,
    review::{self, Review},
    typed, words, writes,
};
use crate::ui::{Marked as _, Says as _};
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure, Gate, fresh_id,
    protocol::{
        Ack, GitBranchChange, GitBranches, GitFile, GitQuery, GitSelection, GitStatus,
        methods::{self, Method},
    },
};
use rune::{El, TextEdit, Tx, col, row, text};
use rune_kit::{
    ButtonVariant, Callout, ControlSize, Divider, Kit, ScrollBar, Select, SelectAppearance,
    SelectOption, SelectState, TextInput,
};

/// The server takes at most this many paths and bytes at once.
const PATHS: usize = 128;
const PATH_BYTES: usize = 64 * 1024;

/// Unsent words. They belong to one checkout and outlive the connection.
#[derive(Default)]
pub(super) struct Draft {
    pub message: TextEdit,
    pub name: TextEdit,
    pub email: TextEdit,
    /// The author filled in from last time, which nobody typed here.
    given: (String, String),
    /// The name for a new branch, while it's being asked for.
    branch: Option<TextEdit>,
}

impl Draft {
    /// The server has this message. Words written since then stay.
    pub fn committed(&mut self, message: &str) {
        if self.message.text.trim() == message {
            self.message.clear();
        }
    }

    /// The server has this branch. Another name typed since then stays.
    fn branched(&mut self, name: &str) {
        self.branch.take_if(|branch| branch.text.trim() == name);
    }

    pub fn author_typed(&self, saved: &Saved) -> bool {
        let now = (self.name.text.trim(), self.email.text.trim());
        let is = |name: &str, email: &str| now == (name, email);
        !is("", "")
            && !is(&self.given.0, &self.given.1)
            && !is(&saved.author_name, &saved.author_email)
    }

    pub fn branch_typed(&self) -> bool {
        let name = self.branch.as_ref();
        name.is_some_and(|name| !name.text.trim().is_empty())
    }
}

/// What a write was meant to do, for checking when its outcome is lost.
#[derive(Clone)]
pub(super) enum Intent {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    Create(String),
    Switch(String),
    Commit,
}

/// Compares the checkout before and after a write that wasn't confirmed.
struct Check {
    request: String,
    intent: Intent,
    /// The checkout's state when it was sent.
    state: String,
    /// The commit it was on. Not known after leaving and coming back.
    head: Option<Option<String>>,
    found: Option<Found>,
}

impl Check {
    /// What an unconfirmed request was meant to do, from the request itself.
    fn of(write: &writes::Write) -> Option<Self> {
        let name = || write.text("name").unwrap_or_default().to_owned();
        let intent = if write.is(methods::GIT_STAGE) {
            Intent::Stage(write.list("paths"))
        } else if write.is(methods::GIT_UNSTAGE) {
            Intent::Unstage(write.list("paths"))
        } else if write.is(methods::GIT_BRANCH_CREATE) {
            Intent::Create(name())
        } else if write.is(methods::GIT_BRANCH_SWITCH) {
            Intent::Switch(name())
        } else if write.is(methods::GIT_COMMIT) {
            Intent::Commit
        } else {
            return None;
        };
        Some(Self {
            request: write.request.clone(),
            intent,
            state: write.text("expectedState")?.to_owned(),
            head: None,
            found: None,
        })
    }
}

enum Found {
    Done(String),
    Untouched,
    Unclear,
}

#[derive(Default)]
pub(super) struct Tree {
    gate: Gate,
    pub status: Option<GitStatus>,
    failure: Option<Failure>,
    branch_gate: Gate,
    branches: Option<GitBranches>,
    branch_failure: Option<Failure>,
    menu: SelectState,
    /// A write is under way, or the look at the checkout that follows it.
    pub busy: bool,
    /// The write has been answered. The next complete read ends `busy`.
    answered: bool,
    /// Why the last write didn't happen.
    pub trouble: Option<Failure>,
    check: Option<Check>,
    pub review: Option<Review>,
    pub draft: Draft,
}

impl Tree {
    /// Empty, for another checkout, and what was typed for this one.
    pub fn next(&mut self) -> (Self, Draft) {
        let mut next = Self {
            gate: self.gate.clone(),
            branch_gate: self.branch_gate.clone(),
            ..Self::default()
        };
        next.gate.reset();
        next.branch_gate.reset();
        (next, std::mem::take(&mut self.draft))
    }

    pub fn prefill(&mut self, saved: &Saved) {
        if self.draft.name.text.is_empty() && self.draft.email.text.is_empty() {
            self.draft.name = TextEdit::new(saved.author_name.clone());
            self.draft.email = TextEdit::new(saved.author_email.clone());
            self.draft.given = (saved.author_name.clone(), saved.author_email.clone());
        }
    }

    /// Whether a lost write still has to be settled.
    pub fn checking(&self) -> bool {
        self.check.is_some()
    }

    /// Whether the checkout on screen can be acted on. [`writable`] also asks
    /// what else is going on in it.
    pub fn ready(&self) -> bool {
        !self.busy
            && self.check.is_none()
            && self.failure.is_none()
            && self.status.as_ref().is_some_and(|status| !status.blocked)
    }

    pub fn read_failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }
}

pub(super) fn tree(app: &mut App) -> &mut Tree {
    &mut app.features.changes.tree
}

/// Always both. Whether a switch leaves commits without a branch depends on
/// what the branches hold now.
pub(super) fn refresh(app: &mut App) {
    settled_elsewhere(app);
    load(app);
    load_branches(app);
}

/// The recovery list in the main view can also settle a lost write. Anything
/// still unconfirmed here is taken up again, even after leaving and coming
/// back or restarting the app.
fn settled_elsewhere(app: &mut App) {
    if let Some(check) = &app.features.changes.tree.check {
        if writes::unconfirmed(app, &check.request) {
            return;
        }
        tree(app).check = None;
    }
    let waiting = place(app).and_then(|place| writes::git(app, &place));
    if let Some(waiting) = waiting.filter(|waiting| !waiting.sending) {
        tree(app).check = Check::of(&waiting.write);
    }
}

fn query(place: &Place) -> GitQuery {
    GitQuery {
        project_id: place.project.clone(),
        thread_id: place.thread.clone(),
    }
}

pub(super) fn load(app: &mut App) {
    let Some(place) = access::open(app) else {
        return;
    };
    if !app.allows(methods::GIT_STATUS, Some(&place.project)) {
        return;
    }
    let Some(ticket) = tree(app).gate.begin() else {
        return;
    };
    access::read(
        app,
        methods::GIT_STATUS,
        query(&place),
        &place.project,
        move |app, result| {
            let state = tree(app);
            let Some(again) = state.gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(status) => {
                    state.failure = None;
                    state.status = Some(status);
                    compare(state);
                }
                Err(failure) => {
                    // Keep the last look on screen, without actions, while the
                    // server is only out of reach.
                    if !matches!(failure, Failure::Offline | Failure::Unconfirmed) {
                        state.status = None;
                    }
                    state.failure = Some(failure);
                }
            }
            if again {
                load(app);
            } else if std::mem::take(&mut state.answered) {
                // Until now the old state was on screen, and any write from
                // it would have been refused.
                state.busy = false;
            }
            super::pulls::follow_branch(app);
        },
    );
}

fn load_branches(app: &mut App) {
    let Some(place) = access::open(app) else {
        return;
    };
    if !app.allows(methods::GIT_BRANCH_LIST, Some(&place.project)) {
        return;
    }
    let Some(ticket) = tree(app).branch_gate.begin() else {
        return;
    };
    access::read(
        app,
        methods::GIT_BRANCH_LIST,
        query(&place),
        &place.project,
        move |app, result| {
            let state = tree(app);
            let Some(again) = state.branch_gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(branches) => {
                    state.branch_failure = None;
                    state.branches = Some(branches);
                    compare(state);
                }
                Err(failure) => {
                    state.branch_failure = Some(failure);
                    state.branches = None;
                }
            }
            if again {
                load_branches(app);
            }
        },
    );
}

/// Work out what a lost write did from what the checkout looks like now.
fn compare(state: &mut Tree) {
    // Wait for whichever read is still on its way.
    if state.gate.busy() || state.branch_gate.busy() {
        return;
    }
    let (Some(check), Some(now)) = (&mut state.check, &state.status) else {
        return;
    };
    let find = |path: &String| now.files.iter().find(|file| file.path == *path);
    let done = match &check.intent {
        Intent::Stage(paths) => paths
            .iter()
            .all(|path| find(path).is_none_or(|file| file.worktree.is_none()))
            // One that isn't listed has no change at all any more.
            .then(|| match paths.iter().all(|path| find(path).is_some()) {
                true => "Those files are staged.".to_owned(),
                false => "Those files have nothing left to stage.".to_owned(),
            }),
        Intent::Unstage(paths) => paths
            .iter()
            .all(|path| find(path).is_none_or(|file| file.index.is_none()))
            .then(|| "Those files aren’t staged any more.".to_owned()),
        Intent::Create(name) => state
            .branches
            .as_ref()
            .is_some_and(|list| list.branches.iter().any(|branch| branch.name == *name))
            .then(|| format!("The branch {} exists.", words::name(name))),
        Intent::Switch(name) => (now.branch.as_ref() == Some(name))
            .then(|| format!("The checkout is on {}.", words::name(name))),
        Intent::Commit => (check.head.as_ref().is_some_and(|head| now.head != *head)).then(|| {
            let head = now.head.as_deref().map(words::sha).unwrap_or_default();
            format!("The branch has a new commit, {head}. Check its message before going on.")
        }),
    };
    check.found = Some(match done {
        Some(words) => Found::Done(words),
        // The status says nothing about other branches.
        None if matches!(check.intent, Intent::Create(_)) && state.branches.is_none() => {
            Found::Unclear
        }
        None if now.state == check.state => Found::Untouched,
        None => Found::Unclear,
    });
}

/// Finish any write: keep the reason, and look at the checkout again.
pub(super) fn wrote(
    app: &mut App,
    place: &Place,
    request: String,
    intent: Intent,
    before: GitStatus,
    failure: Option<Failure>,
) {
    let revoked = failure.as_ref().is_some_and(Failure::revoked);
    if !at(app, place) {
        if let Some(failure) = failure.filter(|failure| !failure.uncertain()) {
            let words = words::explain(&failure).map_or_else(
                || failure.to_string(),
                |(title, _)| format!("{title}. Nothing was changed."),
            );
            app.notify(words);
        }
        return;
    }
    if revoked {
        // Nothing was done. The panel says that access ended.
        return;
    }
    if failure.is_some() {
        // The row that was pressed may be gone.
        app.follow = Some(("tree-refresh".into(), &[]));
    }
    let state = tree(app);
    state.answered = true;
    state.trouble = failure;
    if state.trouble.as_ref().is_some_and(Failure::uncertain) {
        state.trouble = None;
        state.check = Some(Check {
            request,
            intent,
            state: before.state,
            head: Some(before.head),
            found: None,
        });
    }
    refresh(app);
}

/// Everything a write needs, taken from what's on screen.
pub(super) fn start(app: &mut App) -> Option<(Place, GitStatus)> {
    let place = access::open(app)?;
    if !app.features.changes.tree.ready() || writes::git(app, &place).is_some() {
        return None;
    }
    let state = tree(app);
    let status = state.status.clone()?;
    state.busy = true;
    state.trouble = None;
    Some((place, status))
}

fn select(app: &mut App, method: Method<GitSelection, Ack>, paths: Vec<String>, stage: bool) {
    let Some((place, status)) = start(app) else {
        return;
    };
    let request_id = fresh_id();
    let input = GitSelection {
        request_id: request_id.clone(),
        project_id: place.project.clone(),
        thread_id: place.thread.clone(),
        expected_state: status.state.clone(),
        paths: paths.clone(),
    };
    let what = match paths.as_slice() {
        [path] => words::name(path),
        many => words::count(many.len(), "file", "files"),
    };
    let (label, intent) = if stage {
        (format!("Stage {what}"), Intent::Stage(paths))
    } else {
        (format!("Unstage {what}"), Intent::Unstage(paths))
    };
    let project = place.project.clone();
    writes::send(app, method, input, &project, label, move |app, result| {
        wrote(app, &place, request_id, intent, status, result.err());
    });
}

/// The commit a switch would leave where no branch leads to it.
fn stranded(app: &App) -> Option<String> {
    let state = &app.features.changes.tree;
    let status = state.status.as_ref().filter(|now| now.branch.is_none())?;
    let head = status.head.as_ref()?;
    let tips = &state.branches.as_ref()?.branches;
    (!tips.iter().any(|branch| branch.head == *head)).then(|| head.clone())
}

fn switch(app: &mut App, name: String) {
    let Some(head) = stranded(app) else {
        return branch(app, name, false);
    };
    app.ask(Confirm {
        title: "Leave a commit that may have no branch?".into(),
        body: format!(
            "No branch ends at {}, the commit you’re on, and switching to {} doesn’t bring it along. If no branch contains it, Git may delete it later.\n\nIf you aren’t sure, cancel and create a new branch first. The branch starts at this commit.",
            words::sha(&head),
            words::name(&name),
        ),
        action: "Switch anyway".into(),
        danger: true,
        run: Box::new(move |app| {
            // What was read may have changed while the question was open.
            if stranded(app).as_ref() == Some(&head) {
                branch(app, name, false);
            } else {
                app.notify(
                    "The checkout changed while the question was open, so nothing was switched. Choose the branch again.",
                );
            }
        }),
    });
}

fn branch(app: &mut App, name: String, create: bool) {
    let Some((place, status)) = start(app) else {
        return;
    };
    let request_id = fresh_id();
    let input = GitBranchChange {
        request_id: request_id.clone(),
        project_id: place.project.clone(),
        thread_id: place.thread.clone(),
        expected_state: status.state.clone(),
        name: name.clone(),
    };
    let (method, label, intent) = if create {
        (
            methods::GIT_BRANCH_CREATE,
            format!("Create branch {}", words::name(&name)),
            Intent::Create(name.clone()),
        )
    } else {
        (
            methods::GIT_BRANCH_SWITCH,
            format!("Switch to {}", words::name(&name)),
            Intent::Switch(name.clone()),
        )
    };
    let project = place.project.clone();
    writes::send(app, method, input, &project, label, move |app, result| {
        if result.is_ok() {
            let shown = words::name(&name);
            if create {
                typed(app, &place, |draft, _| draft.branched(&name));
                app.notify(if status.branch.is_none() && !status.files.is_empty() {
                    // Switching needs a clean checkout, and the branch won't
                    // follow a commit made after it.
                    format!("Created {shown} at the last commit. The edits here aren’t on it.")
                } else {
                    format!("Created {shown}. Choose it to switch.")
                });
            } else {
                app.notify(format!("Switched to {shown}"));
            }
        }
        wrote(app, &place, request_id, intent, status, result.err());
    });
}

/// A branch whose first answer was lost.
pub(super) fn resumed(app: &mut App, item: &lil_rune_core::Prepared) {
    if item.method != methods::GIT_BRANCH_CREATE.name() {
        return;
    }
    let Ok(input) = item.value() else { return };
    if let (Some(place), Some(name)) = (super::meant(&input), input["name"].as_str()) {
        typed(app, &place, |draft, _| draft.branched(name));
    }
}

/// Why Git would refuse this name. The server has the final say.
fn name_problem(name: &str, branches: Option<&GitBranches>) -> Option<&'static str> {
    let odd = |c: char| !(c.is_ascii_alphanumeric() || "-_./".contains(c));
    if name.contains(odd) {
        return Some("Use letters, numbers, dashes, dots and slashes.");
    }
    let shape = name.starts_with(['-', '/', '.'])
        || name.ends_with(['/', '.'])
        || name.contains("..")
        || name.contains("//")
        || name.ends_with(".lock")
        || name == "HEAD"
        || name.len() > 240;
    if shape {
        return Some("Git doesn’t allow that name.");
    }
    branches
        .is_some_and(|list| list.branches.iter().any(|branch| branch.name == name))
        .then_some("That branch already exists.")
}

pub(super) fn view(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.changes.tree;
    if state.review.is_some() {
        return review::view(app, k);
    }
    let Some(status) = &state.status else {
        return match &state.failure {
            Some(failure) => {
                let (title, detail) = words::explain(failure)
                    .map(|(title, detail)| (title.to_owned(), detail.to_owned()))
                    .unwrap_or_else(|| ("Can’t read this checkout".into(), failure.to_string()));
                words::message(k, &title, &detail, refresh_button(k, "Try again"))
            }
            None => ui::loading(k, "Reading the checkout"),
        };
    };
    let mut page = col()
        .w_full()
        .h_full()
        .child(branch_bar(app, state, status, k, layer).key("branches"));
    let notes = notes(app, state, state.trouble.as_ref(), status, k);
    if !notes.is_empty() {
        page = page.child(notices(notes));
    }
    let groups = Groups::of(status);
    if status.files.is_empty() {
        let detail = match &status.head {
            Some(_) => "Nothing listed here has changed since the last commit.",
            None => "Nothing to commit yet. Files you add show up here.",
        };
        let detail = format!("{detail} {}", words::PRIVATE);
        return page.child(
            ui::empty(k, "No changes", &detail)
                .key("empty")
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        );
    }
    let writable = writable(app, state);
    let mut lists = col()
        .w_full()
        .pb(8.0)
        .children(section(
            k,
            "Conflicts",
            &groups.conflicts,
            writable,
            Act::None,
        ))
        .children(section(k, "Staged", &groups.staged, writable, Act::Unstage))
        .children(section(k, "Changes", &groups.changed, writable, Act::Stage))
        .children(section(
            k,
            "Untracked",
            &groups.untracked,
            writable,
            Act::Stage,
        ));
    if groups.staged.is_empty() && !status.blocked {
        lists = lists.child(
            text("Stage a file to review its changes and commit them.")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .px(12.0)
                .pt(8.0)
                .w_full()
                .wrap(),
        );
    }
    lists = lists.child(
        text(words::PRIVATE)
            .font(k.ty.small)
            .color(k.c.text_muted)
            .px(12.0)
            .pt(8.0)
            .w_full()
            .wrap(),
    );
    page = page.child(
        lists
            .key("tree-files")
            .scroll(rune::ScrollSpec::default())
            .scroll_margin(ui::ROOM)
            .scroll_bar(k)
            .grow(1.0)
            .shrink()
            .min_h(0.0),
    );
    if groups.staged.is_empty() {
        return page;
    }
    let staged = words::count(groups.staged.len(), "file staged", "files staged");
    page.child(Divider::horizontal().build(k)).child(
        row()
            .key("review-row")
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(8.0)
            .items_center()
            .child(text(staged).font(k.ty.small).color(k.c.text_muted))
            .child(row().grow(1.0))
            .child(ui::button(
                k,
                "review",
                "Review and commit",
                ButtonVariant::Contrast,
                !state.busy && state.check.is_none(),
                |app, tx| {
                    review::open(app);
                    tx.focus_when_shown("commit-message", tx.by_keys());
                },
            )),
    )
}

/// Whether this connection may change this checkout right now.
pub(super) fn writable(app: &App, state: &Tree) -> bool {
    state.ready()
        && access::open(app).is_some_and(|place| {
            app.allows(methods::GIT_STAGE, Some(&place.project))
                && writes::git(app, &place).is_none()
        })
}

fn refresh_button(k: &Kit, label: &str) -> El {
    ui::button(
        k,
        "tree-refresh",
        label,
        ButtonVariant::Ghost,
        // On even while reading, so pressing it keeps the keyboard focus.
        true,
        |app, _| {
            // Reading again can move this button.
            app.pass("tree-refresh", "tree-refresh");
            tree(app).trouble = None;
            refresh(app);
        },
    )
}

fn branch_bar(app: &App, state: &Tree, status: &GitStatus, k: &Kit, layer: &mut Vec<El>) -> El {
    let writable = writable(app, state);
    let branches = state.branches.as_ref();
    let options: Vec<SelectOption> = branches
        .iter()
        .flat_map(|list| &list.branches)
        .map(|branch| SelectOption::new(branch.name.clone(), words::name(&branch.name)))
        .collect();
    let head = status.head.as_deref().map(words::sha);
    let branch_name = status.branch.as_deref().map(words::name);
    let shown = match (&branch_name, &head) {
        (Some(branch), Some(_)) => branch.clone(),
        (Some(branch), None) => format!("{branch} (no commits yet)"),
        (None, Some(head)) => format!("Detached at {head}"),
        (None, None) => "No branch".into(),
    };
    let choose = Select::options("branch", options)
        .marked(k)
        .label("Branch")
        .appearance(SelectAppearance::Field)
        .control_size(ControlSize::Regular)
        .fill()
        .max_height(320.0)
        .current(status.branch.as_deref())
        .current_label(Some(shown))
        // On while a choice is being made, so it keeps the keyboard focus.
        .disabled(!(writable || state.busy) || head.is_none() || branches.is_none())
        .open_state(&state.menu, |app: &mut App| {
            &mut app.features.changes.tree.menu
        })
        .on_choose(|app: &mut App, name: &str, _: &mut Tx| {
            let now = tree(app).status.as_ref().and_then(|s| s.branch.clone());
            if tree(app).busy {
                app.notify("Another change is on its way, so nothing was done. Try again.");
            } else if now.as_deref() != Some(name) {
                switch(app, name.to_owned());
            }
        })
        .build(k, layer);
    let mut bar = col().w_full().px(10.0).pb(8.0).gap(8.0).child(
        row()
            .w_full()
            .gap(4.0)
            .items_center()
            .child(choose.grow(1.0).shrink().min_w(0.0))
            .child(ui::button(
                k,
                "new-branch",
                "New branch",
                ButtonVariant::Ghost,
                writable && head.is_some() && state.draft.branch.is_none(),
                |app, tx| {
                    tree(app).draft.branch = Some(TextEdit::default());
                    tx.focus("branch-name", tx.by_keys());
                },
            ))
            .child(refresh_button(k, "Refresh")),
    );
    if let Some(naming) = &state.draft.branch {
        let name = naming.text.trim().to_owned();
        let problem = name_problem(&name, branches).filter(|_| !name.is_empty());
        let ready = writable && !name.is_empty() && problem.is_none();
        let submit = move |app: &mut App, tx: &mut Tx| {
            let state = tree(app);
            let name = state
                .draft
                .branch
                .as_ref()
                .map(|name| name.text.trim().to_owned());
            let fits = |name: &String| {
                !name.is_empty() && name_problem(name, state.branches.as_ref()).is_none()
            };
            if let Some(name) = name.filter(fits) {
                branch(app, name, true);
                // Shown until the server agrees, then the form goes away.
                tx.focus("tree-refresh", tx.by_keys());
            }
        };
        let hint = match (problem, &branch_name, &head) {
            (Some(problem), ..) => problem.to_owned(),
            (None, Some(branch), _) => {
                format!("Starts at the last commit on {branch}. You stay on {branch}.")
            }
            (None, None, Some(head)) => format!("Starts at {head}. The checkout stays there."),
            (None, None, None) => String::new(),
        };
        bar = bar.child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    TextInput::new(naming)
                        .invalid(problem.is_some())
                        .label("New branch name")
                        .placeholder("Branch name")
                        .width(None)
                        .on_edit(|app: &mut App| {
                            tree(app).draft.branch.get_or_insert_with(TextEdit::default)
                        })
                        .on_submit(submit)
                        .build(k)
                        .key("branch-name")
                        .append_control_description(&hint)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(ui::button(
                    k,
                    "branch-cancel",
                    "Cancel",
                    ButtonVariant::Ghost,
                    true,
                    |app, tx| {
                        tree(app).draft.branch = None;
                        tx.focus_when_shown("new-branch", tx.by_keys());
                    },
                ))
                .child(ui::button(
                    k,
                    "branch-create",
                    "Create",
                    ButtonVariant::Contrast,
                    ready,
                    submit,
                )),
        );
        let line = text(hint)
            .font(k.ty.small)
            .w_full()
            .wrap_anywhere()
            .key("branch-hint");
        bar = bar.child(if problem.is_some() {
            rune_kit::headless::TextField::error_live_region(line.color(k.c.danger.fg))
        } else {
            line.color(k.c.text_muted).a11y_hidden()
        });
    }
    bar
}

/// Notes come and go, so each keeps a place of its own.
pub(super) fn notices(notes: Vec<El>) -> El {
    let keyed = notes
        .into_iter()
        .enumerate()
        .map(|(index, note)| note.key(format!("note-{index}")));
    col()
        .key("notes")
        .w_full()
        .px(12.0)
        .pb(8.0)
        .gap(8.0)
        .children(keyed)
}

/// Anything the person should know before acting, most urgent first.
pub(super) fn notes(
    app: &App,
    state: &Tree,
    trouble: Option<&Failure>,
    status: &GitStatus,
    k: &Kit,
) -> Vec<El> {
    let mut notes = vec![];
    if let Some(check) = &state.check {
        notes.push(checked(k, state, check, status));
    } else if let Some(failure) = trouble {
        notes.push(words::trouble(k, failure));
    } else if !state.busy && place(app).is_some_and(|place| writes::git(app, &place).is_some()) {
        notes.push(ui::note(
            k,
            "Another change to this checkout isn’t finished yet. Wait for it before making one here.",
        ));
    }
    let failure = state.failure.as_ref().or(state.branch_failure.as_ref());
    if let Some(failure) = failure.filter(|failure| !app.bannered(failure)) {
        notes.push(words::trouble(k, failure));
    }
    let warn = |title: &str, words: &str| {
        Callout::warning()
            .wrap_anywhere()
            .title(title)
            .description(words)
            .build(k)
    };
    if status.blocked {
        let conflicts = status.files.iter().any(conflicted);
        notes.push(if conflicts {
            warn(
                "Resolve the conflicts first",
                "Edit the conflicted files and finish the merge or rebase in a terminal, then refresh.",
            )
        } else {
            warn(
                "Git actions are paused here",
                "A merge, rebase or similar is unfinished, a changed file is too large or unsupported, or a file with a private name, such as .env, is staged. Finish in a terminal, then refresh.",
            )
        });
    }
    if status.branch.is_none() && status.head.is_some() && !status.blocked {
        notes.push(warn(
            "Not on a branch",
            if !status.files.is_empty() {
                "To keep this work, commit it first. Then create a branch, which starts at that commit, and switch to it."
            } else if stranded(app).is_some() {
                "No branch ends at the commit you’re on. If none contains it, create a branch to keep it, then switch to it."
            } else {
                "A commit made here won’t belong to any branch until you create one after it."
            },
        ));
    }
    let allowed =
        place(app).is_some_and(|place| app.allows(methods::GIT_STAGE, Some(&place.project)));
    if !allowed {
        notes.push(ui::note(
            k,
            "This connection can look but not make changes.",
        ));
    }
    notes
}

fn checked(k: &Kit, state: &Tree, check: &Check, now: &GitStatus) -> El {
    let what = match &check.intent {
        Intent::Stage(_) => "Staging",
        Intent::Unstage(_) => "Unstaging",
        Intent::Create(_) => "Creating the branch",
        Intent::Switch(_) => "Switching branch",
        Intent::Commit => "The commit",
    };
    let reading = state.gate.busy() || state.branch_gate.busy();
    let (title, words) = match &check.found {
        _ if reading => (
            "Checking what happened".to_owned(),
            format!("{what} wasn’t confirmed."),
        ),
        Some(Found::Done(words)) => ("It looks done".to_owned(), words.clone()),
        Some(Found::Untouched) => (
            "Nothing changed".to_owned(),
            format!("{what} didn’t happen. The checkout is exactly as it was, so you can try again."),
        ),
        // It was sent before this page was opened, so there's nothing to
        // compare the latest commit with.
        Some(Found::Unclear) if matches!(check.intent, Intent::Commit) && check.head.is_none() => (
            "An earlier commit wasn’t confirmed".to_owned(),
            match now.head.as_deref().map(words::sha) {
                Some(head) => format!("The checkout has changed since it was sent, so it was probably made. The latest commit is {head}. Check its message before committing again."),
                None => "The checkout has changed since it was sent, but has no commits. Look at it closely before committing again.".into(),
            },
        ),
        Some(Found::Unclear) => (
            format!("{what} may be partly done"),
            "The checkout is different, but not in the way expected. Look at it closely before doing anything else.".to_owned(),
        ),
        None => (
            format!("{what} wasn’t confirmed"),
            "The checkout couldn’t be read either. Refresh to check it.".to_owned(),
        ),
    };
    let request = check.request.clone();
    Callout::warning()
        .wrap_anywhere()
        .says(title, words)
        .child(row().key("tree-checked-row").pt(6.0).child(ui::button(
            k,
            "tree-checked",
            "I checked it",
            ButtonVariant::Neutral,
            !reading && check.found.is_some(),
            move |app, _| {
                app.dismiss(&request);
                tree(app).check = None;
                app.focus = Some("tree-refresh".into());
                refresh(app);
            },
        )))
        .build(k)
        .role("alert")
}

/// Git marks an unmerged path with U, or the same letter on both sides.
pub(super) fn conflicted(file: &GitFile) -> bool {
    matches!(
        (file.index.as_deref(), file.worktree.as_deref()),
        (Some("U"), _) | (_, Some("U")) | (Some("A"), Some("A")) | (Some("D"), Some("D"))
    )
}

#[derive(Default)]
struct Groups<'a> {
    conflicts: Vec<(&'a str, &'a str)>,
    staged: Vec<(&'a str, &'a str)>,
    changed: Vec<(&'a str, &'a str)>,
    untracked: Vec<(&'a str, &'a str)>,
}

impl<'a> Groups<'a> {
    fn of(status: &'a GitStatus) -> Self {
        let mut groups = Self::default();
        for file in &status.files {
            let path = file.path.as_str();
            if conflicted(file) {
                groups.conflicts.push((path, "U"));
                continue;
            }
            if let Some(mark) = &file.index {
                groups.staged.push((path, mark));
            }
            match file.worktree.as_deref() {
                Some("?") => groups.untracked.push((path, "?")),
                Some(mark) => groups.changed.push((path, mark)),
                None => {}
            }
        }
        groups
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    None,
    Stage,
    Unstage,
}

impl Act {
    fn words(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Stage => "Stage",
            Self::Unstage => "Unstage",
        }
    }

    fn run(self, app: &mut App, paths: Vec<String>) {
        match self {
            Self::None => {}
            Self::Stage => select(app, methods::GIT_STAGE, paths, true),
            Self::Unstage => select(app, methods::GIT_UNSTAGE, paths, false),
        }
    }
}

/// As many of these paths as one request takes.
fn batch(files: &[(&str, &str)]) -> Vec<String> {
    let mut bytes = 0;
    files
        .iter()
        .take(PATHS)
        .map(|(path, _)| (*path).to_owned())
        .take_while(|path| {
            bytes += path.len();
            bytes <= PATH_BYTES
        })
        .collect()
}

fn section(k: &Kit, title: &str, files: &[(&str, &str)], ready: bool, act: Act) -> Option<El> {
    if files.is_empty() {
        return None;
    }
    let key = title.to_lowercase();
    let mut head = row()
        .w_full()
        .min_h(32.0)
        .pl(12.0)
        .pr(6.0)
        .gap(6.0)
        .items_center()
        .child(
            text(title.to_owned())
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .role("heading")
                .level(3),
        )
        .child(
            text(files.len().to_string())
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
        .child(row().grow(1.0));
    if act != Act::None {
        let paths = batch(files);
        let some = paths.len() < files.len();
        let label = if some {
            format!("{} first {}", act.words(), paths.len())
        } else {
            format!("{} all", act.words())
        };
        let name = format!("{label} in {key}");
        let small = k.ty.small;
        head = head.child(
            rune_kit::Button::new(label.clone())
                .label_with(move |_, color| text(label).font(small).color(color))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .disabled(!ready)
                .on_press(move |app: &mut App, tx: &mut Tx| {
                    act.run(app, paths.clone());
                    let next = if act == Act::Stage {
                        "review"
                    } else {
                        "tree-refresh"
                    };
                    tx.focus_when_shown(next, tx.by_keys());
                })
                .build(k)
                .label(name)
                .key(format!("{key}-all")),
        );
    }
    let rows = files.iter().enumerate().map(|(index, (path, mark))| {
        // Acting on a file moves it away, so focus goes to a neighbor.
        let near = files
            .get(index + 1)
            .or(index.checked_sub(1).map(|at| &files[at]));
        let next = near.map(|(path, _)| format!("{key}/{path}"));
        file_row(k, &key, path, mark, ready, (act, next))
    });
    Some(col().key(key.clone()).w_full().child(head).children(rows))
}

fn file_row(
    k: &Kit,
    key: &str,
    path: &str,
    mark: &str,
    ready: bool,
    (act, next): (Act, Option<String>),
) -> El {
    let (_, words, _) = patch::mark(k, mark);
    // Raw for the request and the clipboard, spelled out for reading.
    let (raw, shown) = (path.to_owned(), words::name(path));
    let mut line = row()
        .key(format!("{key}/{path}"))
        .role("group")
        .label(format!("{shown}, {words}"))
        .w_full()
        .min_h(28.0)
        .pl(12.0)
        .pr(6.0)
        .gap(8.0)
        .items_center()
        .hover_fill(k.c.hover)
        .child(patch::letter(k, mark))
        .child(
            text(shown.clone())
                .font(k.ty.small)
                .color(k.c.text_base)
                .truncate_head()
                .help_when_truncated(shown.clone())
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(ui::icon_button(
            k,
            "copy",
            k.glyph.copy,
            &format!("Copy path {shown}"),
            move |app: &mut App, tx: &mut Tx| {
                tx.copy(raw.clone());
                app.notify("Path copied");
            },
        ));
    if act != Act::None {
        let name = path.to_owned();
        let glyph = if act == Act::Stage {
            &rune_kit::glyphs::PLUS
        } else {
            &rune_kit::glyphs::MINUS
        };
        line = line.child(
            rune_kit::IconButton::new(glyph)
                .variant(rune_kit::IconButtonVariant::GhostMuted)
                .label(format!("{} {shown}", act.words()))
                .disabled(!ready)
                .on_press(move |app: &mut App, tx: &mut Tx| {
                    act.run(app, vec![name.clone()]);
                    match &next {
                        Some(row) => tx.focus_when_shown_in(row.clone(), "act", tx.by_keys()),
                        None if act == Act::Stage => tx.focus_when_shown("review", tx.by_keys()),
                        None => tx.focus("tree-refresh", tx.by_keys()),
                    }
                })
                .build(k)
                .key("act"),
        );
    }
    line
}

#[cfg(test)]
impl Tree {
    pub fn knows(&self, branch: &str) -> bool {
        self.branches
            .as_ref()
            .is_some_and(|list| list.branches.iter().any(|b| b.name == branch))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_unclear_until_the_list_says() {
        let status: GitStatus = serde_json::from_value(serde_json::json!({
            "state": "s", "branch": "main", "head": "a", "files": [],
            "stagedPatch": "", "truncated": false, "blocked": false
        }))
        .unwrap();
        let mut state = Tree {
            status: Some(status),
            check: Some(Check {
                request: "r".into(),
                intent: Intent::Create("new".into()),
                state: "s".into(),
                head: None,
                found: None,
            }),
            ..Tree::default()
        };
        compare(&mut state);
        let found = state.check.unwrap().found;
        assert!(matches!(found, Some(Found::Unclear)));
    }
}
