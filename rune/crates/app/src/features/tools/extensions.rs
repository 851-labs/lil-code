//! Skills and plugins the project offers. Enabling shares one reviewed
//! version with clients. It never runs anything.

use super::{blocked, no_access, part, problem, text, unread, visible};
use crate::ui::{Off as _, Says as _};
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure, Gate, Recovery, fresh_id,
    model::Open,
    protocol::{
        ExtensionEnable, ExtensionInspect, ExtensionKind, ExtensionList, ExtensionRevoke,
        ProjectView,
        methods::{EXTENSION_ENABLE, EXTENSION_INSPECT, EXTENSION_LIST, EXTENSION_REVOKE},
    },
};
use rune::{El, TextEdit, col, row, text as words};
use rune_kit::{Badge, Button, ButtonVariant, Callout, Collapsible, ControlSize, Kit, TextInput};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    kind: Open<ExtensionKind>,
    path: String,
    name: String,
    description: String,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    requested_tools: Vec<String>,
    #[serde(default)]
    compatibility: Option<String>,
    #[serde(default)]
    components: Vec<String>,
    digest: String,
    enabled: bool,
    /// Shown in a review, because an unfamiliar claim still matters.
    #[serde(flatten)]
    more: BTreeMap<String, Value>,
}

#[derive(Clone, Deserialize)]
struct Listed {
    entries: Vec<Entry>,
    stale: Vec<String>,
    truncated: bool,
}

#[derive(Clone, Deserialize)]
struct Content {
    extension: Entry,
    #[serde(default)]
    instructions: Option<String>,
    #[serde(flatten)]
    more: BTreeMap<String, Value>,
}

/// One manifest being reviewed.
#[derive(Default)]
struct Review {
    path: String,
    gate: Gate,
    content: Option<Content>,
    /// The file no longer matches what's on screen.
    outdated: bool,
    failure: Option<Failure>,
}

#[derive(Default)]
pub struct State {
    gate: Gate,
    list: Option<Listed>,
    failure: Option<Failure>,
    review: Review,
    saving: bool,
    change_failure: Option<Failure>,
    finding: bool,
    find: TextEdit,
}

impl State {
    pub fn settled(&mut self) {
        crate::features::clear(&mut self.change_failure);
    }

    pub fn reset(&mut self) {
        self.gate.reset();
        self.review.gate.reset();
        let (gate, review) = (self.gate.clone(), self.review.gate.clone());
        *self = Self::default();
        self.gate = gate;
        self.review.gate = review;
    }

    /// Compare the open review with what the project holds now.
    fn compare(&mut self) {
        let (Some(content), Some(list)) = (&mut self.review.content, &self.list) else {
            return;
        };
        let now = list
            .entries
            .iter()
            .find(|e| e.path == content.extension.path);
        match now {
            Some(now) if now.digest == content.extension.digest => {
                content.extension.enabled = now.enabled;
            }
            Some(_) => self.review.outdated = true,
            // Its own card says the file is missing.
            None if list.stale.contains(&content.extension.path) => {
                self.review.gate.reset();
                self.review = Review {
                    gate: self.review.gate.clone(),
                    ..Review::default()
                };
            }
            // A full list without it means the file is gone or unreadable.
            None if !list.truncated => self.review.outdated = true,
            None => {}
        }
    }
}

fn state(app: &mut App) -> &mut State {
    &mut app.features.tools.extensions
}

fn is_current(app: &App, project: &str) -> bool {
    app.features.tools.project.as_deref() == Some(project)
}

pub fn load(app: &mut App) {
    let Some(project) = app.features.tools.project.clone() else {
        return;
    };
    if blocked(app, EXTENSION_LIST, &project).is_some() {
        return;
    }
    let Some(ticket) = state(app).gate.begin() else {
        return;
    };
    let input = ExtensionList {
        project_id: project,
    };
    // No project here: a project token sees only approved versions, and this
    // page exists to review the others.
    app.load(EXTENSION_LIST, input, None, move |app, result| {
        let state = state(app);
        let Some(again) = state.gate.finish(ticket) else {
            return;
        };
        match result {
            Ok(list) => {
                state.list = Some(list);
                state.failure = None;
                state.compare();
            }
            Err(failure) => {
                if failure.recovery() == Recovery::Access || failure.is("untrusted") {
                    state.list = None;
                    state.review.content = None;
                }
                state.failure = Some(failure);
            }
        }
        if again && visible(app) {
            load(app);
        }
    });
}

fn inspect(app: &mut App, path: String) {
    let Some(project) = app.features.tools.project.clone() else {
        return;
    };
    let state = state(app);
    state.review.gate.reset();
    state.change_failure = None;
    state.review = Review {
        path: path.clone(),
        gate: state.review.gate.clone(),
        ..Review::default()
    };
    let Some(ticket) = state.review.gate.begin() else {
        return;
    };
    let input = ExtensionInspect {
        project_id: project,
        path,
    };
    app.load(EXTENSION_INSPECT, input, None, move |app, result| {
        let review = &mut self::state(app).review;
        if review.gate.finish(ticket).is_none() {
            return;
        }
        match result {
            Ok(content) => review.content = Some(content),
            Err(failure) => review.failure = Some(failure),
        }
    });
}

fn close(app: &mut App) {
    let state = state(app);
    state.review.gate.reset();
    state.review = Review {
        gate: state.review.gate.clone(),
        ..Review::default()
    };
}

/// The button that closes the review. A listed file has it on its card.
fn closer(app: &App) -> String {
    let state = &app.features.tools.extensions;
    let path = &state.review.path;
    let mut entries = state.list.iter().flat_map(|list| &list.entries);
    if entries.any(|entry| entry.path == *path) {
        text::key("ext-inspect-", path)
    } else {
        "ext-close".into()
    }
}

/// Share exactly the version on screen.
fn enable(app: &mut App) {
    let Some(project) = app.features.tools.project.clone() else {
        return;
    };
    let state = state(app);
    if state.saving || state.review.outdated {
        return;
    }
    let Some(content) = &state.review.content else {
        return;
    };
    let entry = &content.extension;
    let (path, name) = (entry.path.clone(), text::line(&entry.name, 60));
    let input = ExtensionEnable {
        request_id: fresh_id(),
        project_id: project.clone(),
        path: path.clone(),
        digest: entry.digest.clone(),
    };
    state.saving = true;
    state.change_failure = None;
    let label = format!("Enable “{name}”");
    let action = label.clone();
    app.send(
        EXTENSION_ENABLE,
        input,
        Some(&project.clone()),
        label,
        move |app, result| {
            if !is_current(app, &project) {
                if let Err(failure) = result {
                    app.missed(&action, &failure);
                }
                return;
            }
            let state = self::state(app);
            state.saving = false;
            match result {
                Ok(_) => {
                    if let Some(content) = &mut state.review.content
                        && content.extension.path == path
                    {
                        content.extension.enabled = true;
                    }
                    app.notify(format!("Enabled “{name}”"));
                    app.follow = Some((closer(app), &["ext-review"]));
                }
                Err(failure) if failure.is("extension_changed") && state.review.path == path => {
                    state.review.outdated = true;
                    app.follow = Some(("ext-current".into(), &["ext-review"]));
                }
                Err(failure) => {
                    state.change_failure = Some(failure);
                    app.reveal = Some("ext-change-problem".into());
                }
            }
            load(app);
        },
    );
}

fn ask_revoke(app: &mut App, path: String, name: String) {
    app.ask(Confirm {
        title: format!("Revoke “{}”?", text::reveal(&name)),
        body: "Clients of this project can’t read it anymore. What they already read can’t be \
               taken back. The file stays where it is."
            .into(),
        action: "Revoke".into(),
        danger: true,
        run: Box::new(move |app| revoke(app, path, name)),
    });
}

fn revoke(app: &mut App, path: String, name: String) {
    let Some(project) = app.features.tools.project.clone() else {
        return;
    };
    let state = state(app);
    if std::mem::replace(&mut state.saving, true) {
        return;
    }
    state.change_failure = None;
    let input = ExtensionRevoke {
        request_id: fresh_id(),
        project_id: project.clone(),
        path,
    };
    let label = format!("Revoke “{name}”");
    let action = label.clone();
    app.send(
        EXTENSION_REVOKE,
        input,
        Some(&project.clone()),
        label,
        move |app, result| {
            if !is_current(app, &project) {
                if let Err(failure) = result {
                    app.missed(&action, &failure);
                }
                return;
            }
            let state = self::state(app);
            state.saving = false;
            match result {
                Ok(_) => {
                    app.notify(format!("Revoked “{name}”"));
                    // The button that was pressed goes away.
                    app.follow = Some(("ext-refresh".into(), &["extensions"]));
                }
                Err(failure) => {
                    state.change_failure = Some(failure);
                    app.reveal = Some("ext-change-problem".into());
                }
            }
            load(app);
        },
    );
}

// Views

pub fn view(app: &App, project: &ProjectView, k: &Kit) -> El {
    let state = &app.features.tools.extensions;
    let body = part(
        k,
        "extensions",
        "Extensions",
        "Skills and plugins found in this project. Enabling one lets the project’s clients read \
         that exact version. It never runs anything or adds text to a conversation.",
    );
    if let Some(failure) = blocked(app, EXTENSION_LIST, &project.project_id) {
        return body.child(no_access(k, &failure, "extension"));
    }
    if !project.trusted || project.path.is_none() {
        return body.child(ui::note(k, "Trust this project to see its extensions."));
    }
    let owner = blocked(app, EXTENSION_ENABLE, &project.project_id).is_none();
    let mut body = body
        .children(
            state
                .failure
                .as_ref()
                .map(|f| unread(k, "ext-problem", "extensions", f)),
        )
        .children(
            state
                .change_failure
                .as_ref()
                .map(|f| problem(k, f).key("ext-change-problem")),
        );
    match &state.list {
        None if state.failure.is_none() => {
            body = body.child(ui::loading(k, "Loading extensions").key("ext-loading"))
        }
        None => {}
        Some(list) => body = entries(app, list, owner, body, k),
    }
    let known = state
        .list
        .as_ref()
        .is_some_and(|list| list.entries.iter().any(|e| e.path == state.review.path));
    if !state.review.path.is_empty() && !known {
        // Not on the list, so it has no card of its own.
        body = body.child(ui::card(k).key("ext-loose").child(loose(app, k)));
    }
    if !owner {
        return body.child(ui::note(
            k,
            "This connection sees only enabled versions. Only the owner can review or change them.",
        ));
    }
    body.child(footer(app, k))
}

fn entries(app: &App, list: &Listed, owner: bool, mut body: El, k: &Kit) -> El {
    if list.entries.is_empty() && list.stale.is_empty() {
        body = body.child(
            ui::note(
                k,
                if owner {
                    "No skills or plugins found in this project."
                } else {
                    "No extensions are enabled for this project."
                },
            )
            .key("ext-none"),
        );
    }
    for entry in &list.entries {
        body = body.child(card(app, entry, list.stale.contains(&entry.path), k));
    }
    for path in &list.stale {
        if !list.entries.iter().any(|e| e.path == *path) {
            body = body.child(missing(app, path, k));
        }
    }
    if list.truncated {
        body = body.child(
            ui::note(
                k,
                "The search stopped early, so there may be more. Inspect one by its path.",
            )
            .key("ext-truncated"),
        );
    }
    body
}

fn badge(k: &Kit, entry: &Entry, stale: bool) -> El {
    let name = match (entry.enabled, stale) {
        (true, _) => "Enabled",
        (_, true) => "Changed since enabled",
        _ => "Not enabled",
    };
    Badge::new(name).build(k)
}

fn card(app: &App, entry: &Entry, stale: bool, k: &Kit) -> El {
    let state = &app.features.tools.extensions;
    let shown = state.review.path == entry.path;
    let name = text::line(&entry.name, 100);
    let path = entry.path.clone();
    let mut actions = row().gap(8.0).items_center().child(
        ui::button(
            k,
            &text::key("ext-inspect-", &entry.path),
            if shown { "Close" } else { "Inspect" },
            ButtonVariant::Neutral,
            !state.saving && (shown || app.allows(EXTENSION_INSPECT, project(app))),
            move |app, _| {
                if shown {
                    close(app);
                } else {
                    inspect(app, path.clone());
                }
            },
        )
        .label(format!(
            "{} {name}",
            if shown { "Close" } else { "Inspect" }
        )),
    );
    if entry.enabled || stale {
        actions = actions.children(revoke_button(app, &entry.path, &name, k));
    }
    let head = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .flex_wrap()
        .child(
            words(name.clone())
                .font(k.ty.body_medium)
                .color(k.c.text_base)
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(badge(k, entry, stale))
        .child(col().grow(1.0))
        .child(actions.key("actions"));
    let mut card = ui::card(k)
        .key(text::key("ext-", &entry.path))
        .role("group")
        .label(name)
        .child(head)
        .child(
            words(text::line(&entry.path, 300))
                .font(k.ty.mono)
                .color(k.c.text_muted)
                .w_full()
                .wrap_anywhere(),
        );
    if shown {
        return card
            .child(rune_kit::Divider::horizontal().build(k))
            .child(review(app, k));
    }
    if !entry.description.trim().is_empty() {
        card = card.child(
            words(text::line(&entry.description, 400))
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .w_full()
                .max_lines(2),
        );
    }
    card
}

fn project(app: &App) -> Option<&str> {
    app.features.tools.project.as_deref()
}

fn revoke_button(app: &App, path: &str, name: &str, k: &Kit) -> Option<El> {
    if !app.allows(EXTENSION_REVOKE, project(app)) {
        return None;
    }
    let (target, title) = (path.to_owned(), name.to_owned());
    Some(
        Button::new("Revoke")
            .off(
                k,
                ButtonVariant::GhostMuted,
                app.features.tools.extensions.saving,
            )
            .control_size(ControlSize::Regular)
            .on_press(move |app: &mut App| ask_revoke(app, target.clone(), title.clone()))
            .build(k)
            .key(text::key("ext-revoke-", path))
            .label(format!("Revoke {name}")),
    )
}

/// An approval whose file is gone or can't be read.
fn missing(app: &App, path: &str, k: &Kit) -> El {
    let name = text::line(path, 200);
    ui::card(k)
        .key(text::key("ext-missing-", path))
        .role("group")
        .label(name.clone())
        .child(
            row()
                .w_full()
                .items_center()
                .gap(10.0)
                .child(
                    words(name.clone())
                        .font(k.ty.mono)
                        .color(k.c.text_base)
                        .wrap_anywhere()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(Badge::new("Missing").build(k))
                .children(revoke_button(app, path, &name, k)),
        )
        .child(ui::note(
            k,
            "This was enabled, but its file is gone or can’t be read. No client can read it.",
        ))
}

/// A review of a file the list doesn't include, under its path.
fn loose(app: &App, k: &Kit) -> El {
    let path = text::line(&app.features.tools.extensions.review.path, 300);
    let head = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(
            words(path.clone())
                .font(k.ty.mono)
                .color(k.c.text_base)
                .wrap_anywhere()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(
            ui::button(
                k,
                "ext-close",
                "Close",
                ButtonVariant::Neutral,
                true,
                |app, _| {
                    app.focus = Some("ext-find-trigger".into());
                    close(app);
                },
            )
            .label(format!("Close {path}")),
        );
    col().w_full().gap(12.0).child(head).child(review(app, k))
}

/// Exactly what the server reported about one manifest.
fn review(app: &App, k: &Kit) -> El {
    let state = &app.features.tools.extensions;
    let review = &state.review;
    let mut view = col()
        .key("ext-review")
        .w_full()
        .gap(12.0)
        .role("group")
        .label("Review");
    if let Some(failure) = &review.failure {
        let again = review.path.clone();
        return view
            .key("ext-review-failed")
            .child(inspect_problem(k, failure))
            .child(row().key("ext-again-row").gap(8.0).child(ui::button(
                k,
                "ext-again",
                "Inspect again",
                ButtonVariant::Neutral,
                true,
                move |app, _| {
                    inspect(app, again.clone());
                    app.focus = Some(closer(app));
                },
            )));
    }
    let Some(content) = &review.content else {
        // Its own key, or the first rows would slide in from the spinner.
        return view
            .key("ext-review-reading")
            .child(ui::loading(k, "Reading the file"));
    };
    let entry = &content.extension;
    let kind = match &entry.kind {
        Open::Known(ExtensionKind::Skill) => "Skill".to_owned(),
        Open::Known(ExtensionKind::Plugin) => "Plugin".to_owned(),
        Open::Unknown(name) => format!("Unknown ({name})"),
    };
    let mut facts = col()
        .w_full()
        .gap(6.0)
        .child(text::fact(k, "Kind", &kind, false));
    if let Some(version) = &entry.version {
        facts = facts.child(text::fact(k, "Version", version, false));
    }
    if !entry.description.trim().is_empty() {
        facts = facts.child(text::fact(k, "Description", &entry.description, false));
    }
    if let Some(needs) = &entry.compatibility {
        facts = facts.child(text::fact(k, "Needs", needs, false));
    }
    if entry.kind.known() != Some(ExtensionKind::Plugin) || !entry.requested_tools.is_empty() {
        let asks = if entry.requested_tools.is_empty() {
            "None".to_owned()
        } else {
            entry.requested_tools.join("\n")
        };
        facts = facts.child(text::fact(k, "Asks to use", &asks, true));
    }
    if entry.kind.known() != Some(ExtensionKind::Skill) || !entry.components.is_empty() {
        let declares = if entry.components.is_empty() {
            "Nothing".to_owned()
        } else {
            entry.components.join("\n")
        };
        facts = facts.child(text::fact(k, "Declares", &declares, true));
    }
    for (name, value) in entry.more.iter().chain(&content.more) {
        let name = format!("Unrecognized: {}", text::line(name, 40));
        facts = facts.child(text::fact(k, &name, &text::pretty(value), true));
    }
    view = view.child(facts.child(text::fact(k, "Fingerprint", &entry.digest, true)));
    view = view.child(match &content.instructions {
        Some(says) => ui::field(
            k,
            "Instructions",
            text::block(k, "ext-instructions", "Instructions", says),
        ),
        None => ui::note(
            k,
            "The server lists what this declares but not its commands or settings. Open the file \
             to read those. Enabling it doesn’t run or grant any of them.",
        ),
    });
    if review.outdated {
        let again = review.path.clone();
        return view.child(
            Callout::warning()
                .wrap_anywhere()
                .says(
                    "This file changed",
                    "What’s above is an older version, so it can’t be enabled.",
                )
                .action(ui::button(
                    k,
                    "ext-current",
                    "Review current version",
                    ButtonVariant::Neutral,
                    !state.saving,
                    move |app, _| {
                        app.focus = Some(closer(app));
                        inspect(app, again.clone());
                    },
                ))
                .build(k)
                .key("ext-outdated")
                .role("alert"),
        );
    }
    if entry.enabled {
        return view.child(ui::note(k, "This version is enabled.").key("ext-current-note"));
    }
    if !app.allows(EXTENSION_ENABLE, project(app)) {
        return view;
    }
    view.child(row().key("ext-decision").child(ui::button(
        k,
        "ext-enable",
        if state.saving {
            "Enabling…"
        } else {
            "Enable this version"
        },
        ButtonVariant::Contrast,
        !state.saving,
        |app, _| enable(app),
    )))
}

fn inspect_problem(k: &Kit, failure: &Failure) -> El {
    let (title, words) = match failure.code() {
        Some("extension_changed") => (
            "This file changed",
            "The enabled version isn’t there anymore. The owner needs to review it again.",
        ),
        Some("not_found") => (
            "No file there",
            "Check the path. Files behind symbolic links aren’t read.",
        ),
        Some("invalid_params") => (
            "This can’t be read as an extension",
            "Check that the path is one of the supported folders and the file is a valid SKILL.md \
             or plugin.json, up to 64 KB.",
        ),
        _ => return problem(k, failure),
    };
    Callout::danger()
        .wrap_anywhere()
        .says(title, words)
        .build(k)
        .role("alert")
}

/// Files change on disk without an event, so checking again is a press.
fn footer(app: &App, k: &Kit) -> El {
    let state = &app.features.tools.extensions;
    let mut find = Collapsible::new("Don’t see one?", state.finding)
        .key("ext-find")
        .ghost()
        .arrow_always()
        .on_toggle(|app: &mut App| {
            let state = self::state(app);
            state.finding = !state.finding;
        });
    if state.finding {
        let go = |app: &mut App| {
            let path = self::state(app).find.text.trim().to_owned();
            if !path.is_empty() {
                inspect(app, path);
            }
        };
        let input = TextInput::new(&state.find)
            .label("Path in the project")
            .placeholder(".agents/skills/review/SKILL.md")
            .width(None)
            .on_edit(|app: &mut App| &mut self::state(app).find)
            .on_submit(move |app: &mut App, _| go(app))
            .build(k)
            .key("ext-path");
        find = find.child(
            col()
                .w_full()
                .gap(8.0)
                .child(ui::note(
                    k,
                    "Files that can’t be read are left out of the list. Inspect one to see why.",
                ))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .child(input.grow(1.0).shrink().min_w(0.0))
                        .child(ui::button(
                            k,
                            "ext-find-go",
                            "Inspect path",
                            ButtonVariant::Neutral,
                            !state.find.text.trim().is_empty(),
                            move |app, _| go(app),
                        )),
                ),
        );
    }
    col()
        .w_full()
        .gap(8.0)
        .child(row().key("ext-refresh-row").child(ui::button(
            k,
            "ext-refresh",
            "Check for changes",
            ButtonVariant::Neutral,
            !state.gate.busy(),
            |app, _| load(app),
        )))
        .child(find.build(k))
}
