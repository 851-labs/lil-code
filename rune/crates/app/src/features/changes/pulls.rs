//! Pull requests on GitHub, read and published through the server's own
//! `gh`. Publishing is public and can't be taken back from here, so it asks
//! with the exact repository, branches and title. When its outcome is lost,
//! the only next step is to look at GitHub.

use super::{Place, access, at, place, tree, typed, words, writes};
use crate::ui::Says as _;
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure, Gate, Prepared, fresh_id,
    protocol::{
        CreatePull, ListPulls, PublishedPull, Pull, PullDetails, PullList, ReadPull, ReviewThread,
        methods,
    },
};
use rune::{El, TextEdit, Tx, col, row, text};
use rune_kit::{
    Badge, BadgeVariant, ButtonVariant, Callout, Checkbox, Divider, Kit, ScrollBar, TextArea,
    TextInput,
};
use serde::Deserialize;
use serde_json::Value;

/// Where most pull requests go, filled in to start with.
const BASE: &str = "main";
const TITLE_BYTES: usize = 256;
const BODY_BYTES: usize = 64 * 1024;

/// Unsent words. They belong to one checkout and outlive the connection.
pub(super) struct Draft {
    repository: TextEdit,
    /// The repository filled in or saved for next time.
    given: String,
    title: TextEdit,
    body: TextEdit,
    base: TextEdit,
    draft: bool,
    /// The form was open when the connection ended.
    reopen: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            repository: TextEdit::default(),
            given: String::new(),
            title: TextEdit::default(),
            body: TextEdit::default(),
            base: TextEdit::new(BASE),
            draft: true,
            reopen: false,
        }
    }
}

impl Draft {
    /// GitHub has these words. Any written since then stay.
    fn published(&mut self, title: &str, body: Option<&str>) {
        if self.title.text.trim() == title {
            self.title.clear();
        }
        if self.body.text.trim_end() == body.unwrap_or_default() {
            self.body.clear();
        }
    }

    pub fn typed(&self) -> bool {
        let differs = |edit: &TextEdit, given: &str| {
            let words = edit.text.trim();
            !words.is_empty() && words != given
        };
        differs(&self.title, "")
            || differs(&self.body, "")
            || differs(&self.base, BASE)
            || differs(&self.repository, &self.given)
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    List,
    Read(u32),
    Create,
}

/// What GitHub has for a branch.
struct Found {
    pulls: Vec<Pull>,
    /// There are others that weren't sent.
    more: bool,
}

impl Found {
    /// Anyone's fork can have a branch with the same name. Only this
    /// repository's own can be what was published.
    fn of(list: PullList, repository: &str) -> Self {
        let sent = u32::try_from(list.pulls.len()).unwrap_or(u32::MAX);
        let ours = |pull: &Pull| {
            let from = pull.head_repository.as_deref();
            from.is_some_and(|from| from.eq_ignore_ascii_case(repository))
        };
        Self {
            more: list.truncated || list.total_count > sent,
            pulls: list.pulls.into_iter().filter(ours).collect(),
        }
    }
}

/// What GitHub shows for a branch whose publication wasn't confirmed.
struct Lost {
    request: String,
    repository: String,
    head: String,
    title: String,
    found: Option<Result<Found, Failure>>,
}

#[derive(Default)]
pub(super) struct Pulls {
    page: Page,
    gate: Gate,
    list: Option<PullList>,
    /// The repository and branch filter the list is for.
    asked: Option<(String, Option<String>)>,
    failure: Option<Failure>,
    only_branch: bool,
    /// The repository of the pull request on screen. The list can move on to
    /// another one.
    source: String,
    detail_gate: Gate,
    details: Option<PullDetails>,
    detail_failure: Option<Failure>,
    /// GitHub took a different commit than the one reviewed.
    moved: Option<String>,
    trouble: Option<Failure>,
    lost: Option<Lost>,
    /// Someone asked for what comes next, so say what it is.
    tell: bool,
    pub draft: Draft,
}

impl Pulls {
    /// The connection ends. Come back to the form if it's open.
    pub fn pause(&mut self) {
        self.draft.reopen = self.page == Page::Create;
    }

    /// Go on with words that were put away.
    pub fn restore(&mut self, draft: Draft) {
        self.draft = draft;
        if std::mem::take(&mut self.draft.reopen) {
            self.page = Page::Create;
        }
    }

    pub fn next(&mut self) -> (Self, Draft) {
        let mut next = Self {
            gate: self.gate.clone(),
            detail_gate: self.detail_gate.clone(),
            ..Self::default()
        };
        next.gate.reset();
        next.detail_gate.reset();
        (next, std::mem::take(&mut self.draft))
    }
}

fn pulls(app: &mut App) -> &mut Pulls {
    &mut app.features.changes.pulls
}

/// Fill in the repository used last time in this project.
pub(super) fn prefill(app: &mut App) {
    let Some(place) = place(app) else {
        return;
    };
    let state = &mut app.features.changes;
    if state.pulls.draft.repository.text.is_empty()
        && let Some(saved) = state.prefs.saved.repositories.get(&place.project)
    {
        state.pulls.draft.repository = TextEdit::new(saved.clone());
        state.pulls.draft.given.clone_from(saved);
        if state.view == super::View::Pulls {
            load(app);
        }
    }
}

pub(super) fn opened(app: &mut App) {
    tree::refresh(app);
    prefill(app);
    settled_elsewhere(app);
    let state = pulls(app);
    if state.list.is_none() {
        load(app);
    }
}

/// "Only from" names the branch that's checked out, so the list has to be
/// that branch's too.
pub(super) fn follow_branch(app: &mut App) {
    let status = app.features.changes.tree.status.as_ref();
    let branch = status.and_then(|status| status.branch.clone());
    let shown = app.features.changes.view == super::View::Pulls;
    let state = pulls(app);
    let asked = state.asked.as_ref().map(|(_, head)| head);
    if !state.only_branch || asked.is_none_or(|head| *head == branch) {
        return;
    }
    if shown {
        return load(app);
    }
    // Opening the page asks again.
    state.gate.reset();
    state.list = None;
}

pub(super) fn refresh(app: &mut App) {
    tree::refresh(app);
    settled_elsewhere(app);
    match pulls(app).page {
        Page::List => load(app),
        Page::Read(number) => read(app, number),
        Page::Create => {}
    }
}

/// The recovery list in the main view can also settle a lost publication.
/// One still unconfirmed is taken up again, even after a restart.
fn settled_elsewhere(app: &mut App) {
    if let Some(lost) = &app.features.changes.pulls.lost {
        if writes::unconfirmed(app, &lost.request) {
            return;
        }
        pulls(app).lost = None;
        load(app);
    }
    let waiting = writes::publication(app).filter(|waiting| !waiting.sending);
    let Some(write) = waiting.map(|waiting| waiting.write) else {
        return;
    };
    if !writes::from_here(app, &write) {
        return;
    }
    let text = |name| write.text(name).unwrap_or_default().to_owned();
    pulls(app).lost = Some(Lost {
        repository: text("repository"),
        head: text("head"),
        title: text("title"),
        found: None,
        request: write.request,
    });
    look(app);
}

/// `owner/name`, or nothing if it doesn't look like one.
fn repository(words: &str) -> Option<String> {
    let words = words.trim();
    let words = words.strip_prefix("https://github.com/").unwrap_or(words);
    let words = words.trim_end_matches('/').trim_end_matches(".git");
    let (owner, name) = words.split_once('/')?;
    let fits = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (fits(owner) && fits(name)).then(|| words.to_owned())
}

fn load(app: &mut App) {
    let Some(place) = place(app) else {
        return;
    };
    if !app.allows(methods::PULL_LIST, Some(&place.project)) {
        return;
    }
    let branch = app.features.changes.tree.status.as_ref();
    let branch = branch.and_then(|status| status.branch.clone());
    let state = pulls(app);
    let Some(repository) = repository(&state.draft.repository.text) else {
        return;
    };
    let head = branch.filter(|_| state.only_branch);
    let asked = (repository.clone(), head.clone());
    if state.asked.as_ref() != Some(&asked) {
        // A different question. Nothing on screen answers it.
        state.gate.reset();
        state.list = None;
        state.failure = None;
    }
    let Some(ticket) = state.gate.begin() else {
        return;
    };
    state.asked = Some(asked);
    let query = ListPulls {
        project_id: place.project.clone(),
        thread_id: place.thread.clone(),
        repository: repository.clone(),
        head,
    };
    let project = place.project.clone();
    access::read(
        app,
        methods::PULL_LIST,
        query,
        &project,
        move |app, result| {
            let state = pulls(app);
            let Some(again) = state.gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(list) => {
                    state.failure = None;
                    let count = usize::try_from(list.total_count).unwrap_or(usize::MAX);
                    state.list = Some(list);
                    if std::mem::take(&mut state.tell) && state.page == Page::List {
                        let words = words::count(count, "open pull request", "open pull requests");
                        app.say.push(words);
                    }
                    remember(app, &place, repository);
                }
                Err(failure) => {
                    if !matches!(failure, Failure::Offline) {
                        state.list = None;
                    }
                    state.failure = Some(failure);
                    state.tell = false;
                }
            }
            if again {
                load(app);
            }
        },
    );
}

/// Save a repository once GitHub has answered for it.
fn remember(app: &mut App, place: &Place, repository: String) {
    typed(app, place, |_, draft| {
        if self::repository(&draft.repository.text).as_ref() == Some(&repository) {
            draft.given = draft.repository.text.trim().to_owned();
        }
    });
    let saved = &mut app.features.changes.prefs.saved.repositories;
    if saved.get(&place.project) != Some(&repository) {
        saved.insert(place.project.clone(), repository);
        super::prefs::save(app);
    }
}

fn open(app: &mut App, repository: String, number: u32) {
    let state = pulls(app);
    state.source = repository;
    state.page = Page::Read(number);
    state.details = None;
    state.detail_failure = None;
    state.detail_gate.reset();
    state.tell = true;
    read(app, number);
}

fn read(app: &mut App, number: u32) {
    let Some(place) = place(app) else {
        return;
    };
    let state = pulls(app);
    let repository = state.source.clone();
    let Some(ticket) = state.detail_gate.begin() else {
        return;
    };
    let query = ReadPull {
        project_id: place.project.clone(),
        thread_id: place.thread.clone(),
        repository,
        number,
    };
    access::read(
        app,
        methods::PULL_READ,
        query,
        &place.project,
        move |app, result| {
            let state = pulls(app);
            let Some(again) = state.detail_gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(details) => {
                    let pull = &details.pull;
                    let name = words::brief(&pull.title, 80);
                    let words = format!("Pull request {number}, {name}, {}", standing(pull));
                    state.details = Some(details);
                    state.detail_failure = None;
                    if std::mem::take(&mut state.tell) {
                        app.say.push(words);
                    }
                }
                Err(failure) => {
                    if !matches!(failure, Failure::Offline) {
                        state.details = None;
                    }
                    state.detail_failure = Some(failure);
                    state.tell = false;
                }
            }
            if again {
                read(app, number);
            }
        },
    );
}

/// Exactly what would be published.
struct Plan {
    place: Place,
    repository: String,
    head: String,
    base: String,
    commit: String,
    title: String,
    body: Option<String>,
    draft: bool,
}

impl Pulls {
    fn lists(&self, number: u32) -> bool {
        let listed = self.asked.as_ref();
        let same = listed.is_some_and(|(repository, _)| *repository == self.source);
        let list = self.list.as_ref().filter(|_| same);
        list.is_some_and(|list| list.pulls.iter().any(|pull| pull.number == number))
    }
}

/// Where in the form something is missing.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Checkout,
    Repository,
    Base,
    Title,
    Body,
}

/// The branch names the server takes for a pull request.
fn publishable(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_./".contains(&b);
    let part = |s: &str| !s.is_empty() && !s.starts_with('.') && !s.ends_with(".lock");
    (1..=250).contains(&name.len())
        && name != "HEAD"
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && name.bytes().all(plain)
        && name.split('/').all(part)
}

/// What would be published, or what's missing.
fn plan(app: &App) -> Result<Plan, (Part, &'static str)> {
    let place = place(app).ok_or((Part::Checkout, "The checkout hasn’t loaded yet."))?;
    let state = &app.features.changes;
    let draft = &state.pulls.draft;
    let repository = repository(&draft.repository.text)
        .ok_or((Part::Repository, "Enter the repository as owner/name."))?;
    let status = state
        .tree
        .status
        .as_ref()
        .ok_or((Part::Checkout, "The checkout hasn’t loaded yet."))?;
    let head = status.branch.clone().ok_or((
        Part::Checkout,
        "The checkout isn’t on a branch. Switch to one first.",
    ))?;
    let commit = status
        .head
        .clone()
        .ok_or((Part::Checkout, "This branch has no commits yet."))?;
    let base = draft.base.text.trim().to_owned();
    if base.is_empty() {
        return Err((Part::Base, "Enter the branch to merge into."));
    }
    if base == head {
        return Err((
            Part::Base,
            "Create a branch for your work first. It can’t merge into itself.",
        ));
    }
    if !publishable(&head) {
        return Err((
            Part::Checkout,
            "The server can’t publish a branch with this name. Rename the branch to use only plain letters, numbers and - _ . /",
        ));
    }
    if !publishable(&base) {
        return Err((
            Part::Base,
            "The server can’t publish to a branch with this name. It takes only plain letters, numbers and - _ . /",
        ));
    }
    let title = draft.title.text.trim().to_owned();
    if title.is_empty() {
        return Err((Part::Title, "Write a title."));
    }
    if title.len() > TITLE_BYTES || title.contains(char::is_control) {
        return Err((Part::Title, "Keep the title to one line, under 256 bytes."));
    }
    if draft.body.text.len() > BODY_BYTES {
        return Err((
            Part::Body,
            "The description is too long. Keep it under 64 KB.",
        ));
    }
    let body = draft.body.text.trim_end();
    Ok(Plan {
        place,
        repository,
        head,
        base,
        commit,
        title,
        body: (!body.is_empty()).then(|| body.to_owned()),
        draft: draft.draft,
    })
}

/// Whether some publication is on its way or unaccounted for, from anywhere.
fn unsettled(app: &App) -> bool {
    app.features.changes.pulls.lost.is_some() || writes::publication(app).is_some()
}

fn ask(app: &mut App) {
    let Ok(plan) = plan(app) else {
        return;
    };
    if unsettled(app) {
        return;
    }
    let kind = if plan.draft {
        "Draft pull request"
    } else {
        "Pull request, ready for review"
    };
    app.ask(Confirm {
        title: "Publish this pull request?".into(),
        body: format!(
            "Repository: {}\nFrom: {} at {}\nInto: {}\nTitle: {}\nDescription: {}\nKind: {kind}\n\nEveryone who can see the repository will see it, and GitHub may notify them. It can be closed later but not unpublished.",
            words::name(&plan.repository),
            words::name(&plan.head),
            words::sha(&plan.commit),
            words::name(&plan.base),
            words::name(&plan.title),
            plan.body
                .as_deref()
                .map_or_else(|| "None".into(), |body| words::brief(body, 120)),
        ),
        action: "Publish".into(),
        danger: false,
        run: Box::new(move |app| {
            // The button that asked is off until GitHub answers.
            app.focus = Some("pulls-back".into());
            publish(app, plan);
        }),
    });
}

fn publish(app: &mut App, plan: Plan) {
    let place = plan.place;
    if unsettled(app) || !at(app, &place) {
        return writes::refused(app);
    }
    pulls(app).trouble = None;
    let request_id = fresh_id();
    let input = CreatePull {
        request_id: request_id.clone(),
        project_id: place.project.clone(),
        thread_id: place.thread.clone(),
        repository: plan.repository.clone(),
        head: plan.head.clone(),
        base: plan.base,
        expected_head: plan.commit.clone(),
        title: plan.title.clone(),
        body: plan.body.clone(),
        draft: plan.draft,
        publish: true,
    };
    let label = format!(
        "Publish “{}” to {}",
        words::brief(&plan.title, 50),
        words::name(&plan.repository)
    );
    let project = place.project.clone();
    let sent = input.clone();
    let what = label.clone();
    writes::send(
        app,
        methods::PULL_CREATE,
        input,
        &project,
        label,
        move |app, result: Result<PublishedPull, _>| {
            let result = match result {
                Ok(made) => return published(app, &sent, made),
                Err(failure) => failure,
            };
            if !at(app, &place) {
                return writes::missed(app, &what, &result);
            }
            let state = pulls(app);
            match result {
                failure if failure.uncertain() => {
                    state.lost = Some(Lost {
                        request: request_id,
                        repository: plan.repository,
                        head: plan.head,
                        title: plan.title,
                        found: None,
                    });
                    // The note about it pushes everything down.
                    app.keep = Some("pull-create");
                    look(app);
                }
                failure => {
                    state.trouble = Some(failure);
                    tree::refresh(app);
                }
            }
        },
    );
}

/// Show the new pull request, and say so if it isn't quite what was reviewed.
fn published(app: &mut App, sent: &CreatePull, made: PublishedPull) {
    app.notify(format!("Published pull request #{}", made.pull.number));
    let place = Place {
        project: sent.project_id.clone(),
        thread: sent.thread_id.clone(),
    };
    typed(app, &place, |_, draft| {
        draft.published(&sent.title, sent.body.as_deref());
    });
    let moved = (!made.head_matches).then(|| {
        format!(
            "The branch moved while this was being published. It starts at {}, not {} which you reviewed.",
            words::sha(&made.pull.head_oid),
            words::sha(&sent.expected_head)
        )
    });
    if !at(app, &place) {
        if let Some(moved) = moved {
            app.notify(format!("Pull request #{}: {moved}", made.pull.number));
        }
        return;
    }
    let state = pulls(app);
    state.lost = None;
    state.moved = moved;
    state.asked = Some((sent.repository.clone(), None));
    state.only_branch = false;
    state.list = None;
    open(app, sent.repository.clone(), made.pull.number);
    load(app);
    app.follow = Some(("pull-back".into(), &["pull-create", "recovery"]));
}

/// A publication that was lost went through.
pub(super) fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    if item.method != methods::PULL_CREATE.name() {
        return;
    }
    let sent = serde_json::from_str::<CreatePull>(item.body());
    if let (Ok(sent), Ok(made)) = (sent, PublishedPull::deserialize(value)) {
        published(app, &sent, made);
    }
}

/// Ask GitHub what it has for the branch, before anything else is offered.
fn look(app: &mut App) {
    let Some(place) = place(app) else {
        return;
    };
    let Some(lost) = &mut pulls(app).lost else {
        return;
    };
    lost.found = None;
    let request = lost.request.clone();
    let query = ListPulls {
        project_id: place.project.clone(),
        thread_id: place.thread.clone(),
        repository: lost.repository.clone(),
        head: Some(lost.head.clone()),
    };
    access::read(
        app,
        methods::PULL_LIST,
        query,
        &place.project,
        move |app, result: Result<PullList, _>| {
            if let Some(lost) = &mut pulls(app).lost
                && lost.request == request
            {
                lost.found = Some(result.map(|list| Found::of(list, &lost.repository)));
                let words = found(lost);
                app.say.push(words);
            }
        },
    );
}

pub(super) fn view(app: &App, k: &Kit, _layer: &mut Vec<El>) -> El {
    let project = place(app).map(|place| place.project);
    if !app.allows(methods::PULL_LIST, project.as_deref()) {
        return ui::empty(
            k,
            "Not permitted",
            "Only the owner’s connection can use GitHub from here.",
        );
    }
    match app.features.changes.pulls.page {
        Page::List => list(app, k),
        Page::Read(number) => details(app, number, k),
        Page::Create => create(app, k),
    }
}

fn scrolled(k: &Kit, key: &str, page: El) -> El {
    page.w_full()
        .px(12.0)
        // Room for the focus ring of what's at the top.
        .pt(4.0)
        .pb(12.0)
        .gap(10.0)
        .key(key.to_owned())
        .scroll(rune::ScrollSpec::default())
        .scroll_margin(ui::ROOM)
        .scroll_bar(k)
}

fn repository_field(app: &App, k: &Kit) -> El {
    TextInput::new(&app.features.changes.pulls.draft.repository)
        .label("GitHub repository")
        .placeholder("owner/name")
        .width(None)
        .on_edit(|app: &mut App| &mut pulls(app).draft.repository)
        .on_submit(|app: &mut App, _: &mut Tx| load(app))
        .build(k)
        .key("repository")
}

fn list(app: &App, k: &Kit) -> El {
    let state = &app.features.changes.pulls;
    let named = repository(&state.draft.repository.text);
    let branch = app.features.changes.tree.status.as_ref();
    let branch = branch.and_then(|status| status.branch.clone());
    let mut page = col().child(
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(repository_field(app, k).grow(1.0).shrink().min_w(0.0))
            .child(ui::button(
                k,
                "pulls-load",
                if state.list.is_some() {
                    "Refresh"
                } else {
                    "Show"
                },
                ButtonVariant::Neutral,
                named.is_some(),
                |app, _| {
                    pulls(app).tell = true;
                    load(app);
                },
            )),
    );
    if let Some(lost) = &state.lost {
        page = page.child(unknown(k, lost).key("lost"));
    }
    let mut tools = row().w_full().gap(8.0).flex_wrap().items_center();
    if let Some(branch) = &branch {
        tools = tools.child(
            Checkbox::new(state.only_branch)
                .label(format!("Only from {}", words::brief(branch, 28)))
                .on_toggle(|app: &mut App| {
                    let state = pulls(app);
                    state.only_branch = !state.only_branch;
                    state.tell = true;
                    load(app);
                })
                .build(k)
                .key("only-branch"),
        );
    }
    let may = app.allows(
        methods::PULL_CREATE,
        place(app).map(|place| place.project).as_deref(),
    );
    tools = tools.child(row().grow(1.0)).child(ui::button(
        k,
        "pull-new",
        "New pull request",
        ButtonVariant::Contrast,
        named.is_some() && may,
        |app, tx| {
            let state = pulls(app);
            state.page = Page::Create;
            state.trouble = None;
            tree::refresh(app);
            tx.focus_when_shown("pull-title", tx.by_keys());
        },
    ));
    page = page.child(tools.key("tools"));
    let known = |failure: &&Failure| state.list.is_some() && app.bannered(failure);
    if let Some(failure) = state.failure.as_ref().filter(|f| !known(f)) {
        page = page.child(words::trouble(k, failure));
    }
    let shown = state.asked.as_ref().map(|(repository, _)| repository);
    page = match &state.list {
        // Typing another name makes these the wrong answers.
        Some(list) if shown == named.as_ref() => rows(k, state, list, page),
        _ if state.gate.busy() => page.child(ui::loading(k, "Asking GitHub")),
        _ if state.failure.is_some() => page,
        _ => page.child(ui::empty(
            k,
            "Pull requests",
            "Enter the GitHub repository this project uses to see its open pull requests.",
        )),
    };
    scrolled(k, "pulls", page)
}

fn rows(k: &Kit, state: &Pulls, list: &PullList, mut page: El) -> El {
    if list.pulls.is_empty() {
        let filter = state.asked.as_ref().and_then(|(_, head)| head.as_ref());
        let detail = match filter {
            Some(branch) => format!(
                "GitHub has no open pull request from {}.",
                words::name(branch)
            ),
            None => "GitHub has no open pull requests in this repository.".into(),
        };
        return page.child(ui::empty(k, "None open", &detail));
    }
    let mut rows = col().w_full();
    for pull in &list.pulls {
        rows = rows.child(pull_row(k, pull));
    }
    page = page.child(rows);
    let total = usize::try_from(list.total_count).unwrap_or(usize::MAX);
    if list.truncated || total > list.pulls.len() {
        page = page.child(ui::note(
            k,
            &format!(
                "Showing {} of {total}. See the rest on GitHub.",
                list.pulls.len()
            ),
        ));
    }
    page
}

fn pull_row(k: &Kit, pull: &Pull) -> El {
    let number = pull.number;
    col()
        .key(format!("pull-{number}"))
        .role("button")
        .label(format!(
            "#{number} {}, {}, {} into {}",
            words::name(&pull.title),
            standing(pull),
            source(pull),
            words::name(&pull.base)
        ))
        .w_full()
        .px(8.0)
        .py(8.0)
        .gap(4.0)
        .radius(k.radius.sm)
        .hover_fill(k.c.hover)
        .focusable(true)
        .focus_ring(2.0, -2.0, k.c.border_focus)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    text(words::name(&pull.title))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap_anywhere(),
                )
                .child(badge(k, pull)),
        )
        .child(
            text(format!(
                "#{number} · {} → {}",
                source(pull),
                words::name(&pull.base)
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .w_full()
            .wrap_anywhere(),
        )
        .on_press(move |app: &mut App, tx: &mut Tx| {
            let state = pulls(app);
            state.moved = None;
            if let Some((repository, _)) = state.asked.clone() {
                open(app, repository, number);
            }
            tx.focus_when_shown("pull-back", tx.by_keys());
        })
}

/// GitHub's word for it, in plain case. An unfamiliar one is kept.
fn plain(word: &str) -> String {
    let words = words::name(&word.replace('_', " ").to_lowercase());
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn standing(pull: &Pull) -> String {
    match (pull.state.as_str(), pull.draft) {
        ("OPEN" | "open", true) => "Draft".into(),
        (state, _) => plain(state),
    }
}

/// The branch, and whose it is when it comes from a fork.
fn source(pull: &Pull) -> String {
    match &pull.head_repository {
        Some(other) if !other.eq_ignore_ascii_case(&pull.repository) => {
            words::name(&format!("{other}:{}", pull.head))
        }
        Some(_) => words::name(&pull.head),
        None => format!("{} (its repository was deleted)", words::name(&pull.head)),
    }
}

fn badge(k: &Kit, pull: &Pull) -> El {
    let words = standing(pull);
    let variant = match words.as_str() {
        "Open" => BadgeVariant::Success,
        "Merged" => BadgeVariant::Accent,
        "Closed" => BadgeVariant::Danger,
        _ => BadgeVariant::Neutral,
    };
    Badge::new(words).variant(variant).non_live().build(k)
}

/// Only a GitHub address is ever opened, whatever the server sent.
fn safe_url(url: &str) -> bool {
    url.starts_with("https://github.com/") && url.chars().all(|c| c.is_ascii_graphic())
}

fn github_button(k: &Kit, key: &str, url: &str) -> El {
    let url = url.to_owned();
    let safe = safe_url(&url);
    ui::button(
        k,
        key,
        "Open on GitHub",
        ButtonVariant::Neutral,
        safe,
        move |app, tx| {
            if tx.open_url(&url).is_err() {
                app.notify("Couldn’t open your browser. Copy the link instead.");
            }
        },
    )
}

/// Each page has its own key, or moving focus from one to the other does nothing.
fn back(k: &Kit, key: &str, title: &str) -> El {
    row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(ui::icon_button(
            k,
            key,
            &rune_kit::glyphs::CHEVRON_LEFT,
            "Back to pull requests",
            |app: &mut App, tx: &mut Tx| {
                let state = pulls(app);
                // Back to the control that led here.
                let from = match state.page {
                    Page::Read(number) if state.lists(number) => format!("pull-{number}"),
                    Page::Read(_) => "repository".into(),
                    _ => "pull-new".into(),
                };
                tx.focus_when_shown(from, tx.by_keys());
                state.page = Page::List;
                state.trouble = None;
                if state.list.is_none() {
                    load(app);
                }
            },
        ))
        .child(
            text(title.to_owned())
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .role("heading")
                .level(2)
                .shrink()
                .min_w(0.0),
        )
}

fn small(k: &Kit, words: impl Into<String>) -> El {
    text(words.into())
        .font(k.ty.small)
        .color(k.c.text_muted)
        .w_full()
        .wrap_anywhere()
}

fn subhead(k: &Kit, words: &str) -> El {
    text(words.to_owned())
        .font(k.ty.small_medium)
        .color(k.c.text_base)
        .role("heading")
        .level(3)
}

fn details(app: &App, number: u32, k: &Kit) -> El {
    let state = &app.features.changes.pulls;
    let mut page = col().child(back(k, "pull-back", &format!("Pull request #{number}")));
    if let Some(words) = &state.moved {
        page = page.child(
            Callout::warning()
                .wrap_anywhere()
                .says("Published at a different commit", words.clone())
                .build(k)
                .role("alert"),
        );
    }
    let known = |failure: &&Failure| state.details.is_some() && app.bannered(failure);
    if let Some(failure) = state.detail_failure.as_ref().filter(|f| !known(f)) {
        page = page.child(words::trouble(k, failure)).child(ui::button(
            k,
            "pull-retry",
            "Try again",
            ButtonVariant::Neutral,
            true,
            move |app, _| {
                app.pass("pull-retry", "pull-back");
                read(app, number);
            },
        ));
    }
    let Some(details) = &state.details else {
        if state.detail_failure.is_none() {
            page = page.child(ui::loading(k, "Asking GitHub"));
        }
        return scrolled(k, "pull", page);
    };
    let pull = &details.pull;
    page = page
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    text(words::name(&pull.title))
                        .font(k.ty.body_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap_anywhere(),
                )
                .child(badge(k, pull)),
        )
        .child(small(k, origin(pull)));
    let link = pull.url.clone();
    page = page.child(
        row()
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .child(github_button(k, "pull-open", &pull.url))
            .child(ui::button(
                k,
                "pull-copy",
                "Copy link",
                ButtonVariant::Ghost,
                safe_url(&pull.url),
                move |app, tx| {
                    tx.copy(link.clone());
                    app.notify("Link copied");
                },
            ))
            .child(ui::button(
                k,
                "pull-refresh",
                "Refresh",
                ButtonVariant::Ghost,
                true,
                move |app, _| {
                    pulls(app).tell = true;
                    read(app, number);
                },
            )),
    );
    if details.truncated {
        page = page.child(
            Callout::neutral()
                .wrap_anywhere()
                .title("Shortened")
                .description("This is only part of it. See the rest on GitHub.")
                .build(k),
        );
    }
    // Written by whoever opened the pull request, so it stays plain text.
    let body = if details.body.trim().is_empty() {
        small(k, "No description.")
    } else {
        text(ui::visible(&details.body))
            .font(k.ty.ui)
            .color(k.c.text_base)
            .selectable(true)
            .w_full()
            .wrap_anywhere()
    };
    page = page.child(Divider::horizontal().build(k)).child(body);
    page = page
        .child(Divider::horizontal().build(k))
        .child(checks(k, details))
        .child(Divider::horizontal().build(k))
        .child(reviews(k, details));
    scrolled(k, "pull", page)
}

fn origin(pull: &Pull) -> String {
    format!(
        "{} · {} → {} · {}",
        words::name(&pull.repository),
        source(pull),
        words::name(&pull.base),
        words::sha(&pull.head_oid)
    )
}

fn checks(k: &Kit, details: &PullDetails) -> El {
    let mut part = col().w_full().gap(6.0).child(subhead(k, "Checks"));
    let total = usize::try_from(details.check_count).unwrap_or(usize::MAX);
    if let Some(state) = &details.check_state {
        part = part.child(small(k, format!("Overall: {}", plain(state))));
    }
    if details.checks.is_empty() {
        return part.child(small(
            k,
            if total == 0 {
                "No checks reported."
            } else {
                "Checks aren’t shown here. See them on GitHub."
            },
        ));
    }
    for check in &details.checks {
        let result = check.conclusion.as_deref().unwrap_or(&check.status);
        let color = match result {
            "SUCCESS" => k.c.success.fg,
            "FAILURE" | "ERROR" | "TIMED_OUT" | "STARTUP_FAILURE" => k.c.danger.fg,
            _ => k.c.text_muted,
        };
        part = part.child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    text(words::name(&check.name))
                        .font(k.ty.small)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap_anywhere(),
                )
                .child(text(plain(result)).font(k.ty.small).color(color)),
        );
    }
    if total > details.checks.len() {
        part = part.child(small(
            k,
            format!("Showing {} of {total}.", details.checks.len()),
        ));
    }
    part
}

fn reviews(k: &Kit, details: &PullDetails) -> El {
    let mut part = col().w_full().gap(8.0).child(subhead(k, "Review"));
    part = part.child(small(
        k,
        match &details.review_decision {
            Some(decision) => plain(decision),
            None => "No decision yet.".into(),
        },
    ));
    for thread in &details.reviews {
        part = part.child(review(k, thread));
    }
    let total = usize::try_from(details.review_count).unwrap_or(usize::MAX);
    if total > details.reviews.len() {
        part = part.child(small(
            k,
            format!("Showing {} of {total} threads.", details.reviews.len()),
        ));
    }
    part
}

fn review(k: &Kit, thread: &ReviewThread) -> El {
    let mut place = words::name(&thread.path);
    if let Some(line) = thread.line {
        place.push_str(&format!(":{line}"));
    }
    if thread.resolved {
        place.push_str(" · resolved");
    }
    if thread.outdated {
        place.push_str(" · outdated");
    }
    let mut card = ui::card(k).padding(10.0).gap(8.0).child(
        text(place)
            .font(k.ty.small_medium)
            .color(k.c.text_base)
            .w_full()
            .wrap_anywhere(),
    );
    for comment in &thread.comments {
        let author = comment.author.as_deref().unwrap_or("Deleted account");
        card = card.child(
            col()
                .w_full()
                .gap(2.0)
                .child(
                    text(words::name(author))
                        .font(k.ty.small)
                        .color(k.c.text_muted),
                )
                .child(
                    text(ui::visible(&comment.body))
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .selectable(true)
                        .w_full()
                        .wrap_anywhere(),
                ),
        );
    }
    let total = usize::try_from(thread.comment_count).unwrap_or(usize::MAX);
    if total > thread.comments.len() {
        let more = total - thread.comments.len();
        card = card.child(small(
            k,
            format!(
                "{} on GitHub.",
                words::count(more, "more comment", "more comments")
            ),
        ));
    }
    card
}

/// Warnings appear above these, and must not move the caret between them.
fn field(k: &Kit, key: &str, label: &str, control: El) -> El {
    ui::field(k, label, control).key(key.to_owned())
}

fn create(app: &App, k: &Kit) -> El {
    let state = &app.features.changes.pulls;
    let draft = &state.draft;
    let status = app.features.changes.tree.status.as_ref();
    let plan = plan(app);
    let missing = plan.as_ref().err().copied();
    // Drawn once, beside the button, and read with the field it's about.
    let told = |part: Part, control: El| match missing {
        Some((where_, words)) if where_ == part => control.append_control_description(words),
        _ => control,
    };
    let mut page = col().child(back(k, "pulls-back", "New pull request"));
    if let Some(lost) = &state.lost {
        page = page.child(unknown(k, lost).key("lost"));
    } else if let Some(waiting) = writes::publication(app) {
        let elsewhere = !writes::from_here(app, &waiting.write);
        let title = "Another pull request isn’t confirmed";
        page = page.children((elsewhere || !waiting.sending).then(|| {
            Callout::warning().wrap_anywhere()
                .title(if waiting.sending { "Another pull request is being published" } else { title })
                .description(if waiting.sending {
                    "Wait for it to finish before publishing this one."
                } else {
                    "Check GitHub, then settle it in the list above the conversation before publishing again."
                })
                .build(k)
        }));
    }
    if let Some(failure) = &state.trouble {
        page = page.child(words::trouble(k, failure));
    }
    page = page
        .children(
            words::hidden(k, "The title", &draft.title.text).map(|note| note.key("odd-title")),
        )
        .children(
            words::hidden(k, "The description", &draft.body.text).map(|note| note.key("odd-body")),
        );
    let from = match status {
        None => "Reading the checkout…".to_owned(),
        Some(status) => match (&status.branch, &status.head) {
            (Some(branch), Some(head)) => {
                format!("{} at {}", words::name(branch), words::sha(head))
            }
            (Some(branch), None) => format!("{}, no commits yet", words::name(branch)),
            (None, _) => "Not on a branch".into(),
        },
    };
    let dirty = status.is_some_and(|status| !status.files.is_empty());
    page = page
        .child(field(k, "repository-field", "Repository", told(Part::Repository, repository_field(app, k))))
        .child(field(k, "from-field", "From",
            text(from)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .w_full()
                .wrap_anywhere(),
        ))
        .child(field(k, "into-field", "Into",
            told(Part::Base, TextInput::new(&draft.base)
                .label("Into")
                .width(None)
                .on_edit(|app: &mut App| &mut pulls(app).draft.base)
                .build(k)
                .key("pull-base")),
        ))
        .child(field(k, "title-field", "Title",
            told(Part::Title, TextInput::new(&draft.title)
                .label("Title")
                .width(None)
                .on_edit(|app: &mut App| &mut pulls(app).draft.title)
                .build(k)
                .key("pull-title")),
        ))
        .child(field(k, "body-field", "Description",
            told(Part::Body, ui::area(TextArea::new(&draft.body)
                .label("Description")
                .width(None)
                .auto_grow(4, 12)
                .return_inserts_newline(true)
                .on_edit(|app: &mut App| &mut pulls(app).draft.body)
                .build(k), "pull-body")),
        ))
        .child(
            Checkbox::new(draft.draft)
                .label("Draft, not ready for review")
                .on_toggle(|app: &mut App| {
                    let draft = &mut pulls(app).draft;
                    draft.draft = !draft.draft;
                })
                .build(k)
                .key("pull-draft"),
        )
        .child(small(
            k,
            "Lil Code doesn’t push. Push the branch yourself first, so GitHub has this exact commit.",
        ));
    page = page.child(small(
        k,
        if dirty {
            "Uncommitted changes won’t be part of it."
        } else {
            "Uncommitted changes won’t be part of it. Ones to files with private names, such as .env, are never listed here."
        },
    ));
    let publishing = writes::publication(app)
        .is_some_and(|waiting| waiting.sending && writes::from_here(app, &waiting.write));
    let ready = plan.is_ok() && !unsettled(app);
    page = page.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                small(k, missing.map_or("", |(_, words)| words))
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            )
            .child(
                ui::button(
                    k,
                    "pull-publish",
                    if publishing {
                        "Publishing…"
                    } else {
                        "Publish…"
                    },
                    ButtonVariant::Contrast,
                    ready,
                    |app, _| ask(app),
                )
                .append_control_description(missing.map_or("", |(_, words)| words)),
            ),
    );
    scrolled(k, "pull-create", page)
}

/// What GitHub has for a publication that wasn't confirmed.
fn found(lost: &Lost) -> String {
    let about = format!("“{}” may already be public.", words::brief(&lost.title, 60));
    let head = words::name(&lost.head);
    match &lost.found {
        None => format!("{about} Asking GitHub what it has for {head}."),
        Some(Err(failure)) => {
            let why = words::explain(failure)
                .map_or_else(|| failure.to_string(), |(title, _)| format!("{title}."));
            let place = words::name(&lost.repository);
            format!("{about} {why} Look at {place} on GitHub yourself.")
        }
        Some(Ok(found)) if found.more => format!(
            "{about} GitHub has more pull requests from branches called {head} than can be listed here. Look there yourself."
        ),
        Some(Ok(found)) if found.pulls.is_empty() => format!(
            "{about} GitHub shows no open pull request from {head} right now. It can take a moment to appear."
        ),
        Some(Ok(found)) => format!(
            "{about} GitHub shows {} open from {head}.",
            words::count(found.pulls.len(), "pull request", "pull requests"),
        ),
    }
}

/// A publication that wasn't confirmed, next to what GitHub shows now.
fn unknown(k: &Kit, lost: &Lost) -> El {
    let title = "Check GitHub before publishing again";
    let mut actions = row().w_full().pt(6.0).gap(6.0).flex_wrap();
    let found_now = lost.found.iter().flatten();
    for pull in found_now.flat_map(|found| &found.pulls) {
        let (repository, number) = (lost.repository.clone(), pull.number);
        actions = actions.child(ui::button(
            k,
            &format!("found-{number}"),
            &format!("See #{number}"),
            ButtonVariant::Neutral,
            true,
            move |app, tx| {
                tx.focus_when_shown("pull-back", tx.by_keys());
                open(app, repository.clone(), number);
            },
        ));
    }
    let request = lost.request.clone();
    let url = format!("https://github.com/{}/pulls", lost.repository);
    actions = actions
        .child(github_button(k, "lost-open", &url))
        .child(ui::button(
            k,
            "lost-again",
            "Check again",
            ButtonVariant::Ghost,
            true,
            |app, _| {
                // One look at a time.
                if pulls(app)
                    .lost
                    .as_ref()
                    .is_some_and(|lost| lost.found.is_some())
                {
                    look(app);
                }
            },
        ))
        .child(ui::button(
            k,
            "lost-checked",
            "I checked GitHub",
            ButtonVariant::Ghost,
            lost.found.is_some(),
            move |app, _| {
                app.pass("lost-checked", "pulls-load");
                app.dismiss(&request);
                settled_elsewhere(app);
            },
        ));
    Callout::warning()
        .wrap_anywhere()
        .says(title, found(lost))
        .child(actions.key("actions"))
        .build(k)
        .role("alert")
}

#[cfg(test)]
impl Pulls {
    pub fn name_repository(&mut self, name: &str) {
        self.draft.repository = TextEdit::new(name);
    }
}

#[cfg(test)]
impl Draft {
    pub fn title(&self) -> &str {
        &self.title.text
    }
}
