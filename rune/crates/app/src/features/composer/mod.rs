//! Drafts, new conversations, replies, steering, the queue and uploads.

mod drafts;
mod files;
mod new;
mod parts;
mod queue;
mod reply;
mod send;
#[cfg(test)]
mod tests;

use crate::{App, Hint, Route, app::EMPTY};
pub use drafts::Place;
use drafts::{Draft, Drafts, Pending};
use lil_rune_core::{
    Failure, Gate, Prepared,
    model::{Snapshot, Thread},
    protocol::{
        Device, Devices, ThreadQuery,
        methods::{
            DEVICE_LIST, QUEUE_ADD, REMOTE_THREAD_START, REMOTE_TURN_START, THREAD_READ,
            THREAD_START, TURN_START, TURN_STEER,
        },
    },
};
use rune::{Cx, El};
use rune_kit::{Kit, SelectState};
use serde_json::Value;
use std::collections::HashSet;

pub use parts::access_name;

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "thread.start",
    "turn.start",
    "turn.steer",
    "attachment.upload",
    "queue.add",
    "queue.list",
    "queue.update",
    "queue.remove",
    "queue.resume",
    "remote.thread.start",
    "remote.turn.start",
    "remote.turn.cancel",
];

#[derive(Default)]
pub struct State {
    pub(super) drafts: Drafts,
    open: Open,
    thread_gate: Gate,
    devices: Vec<Device>,
    /// Whether `devices` came from this server yet, and why not.
    devices_listed: bool,
    devices_failure: Option<Failure>,
    device_gate: Gate,
    menus: Menus,
    /// Files are being dragged over the composer.
    dropping: bool,
    /// Conversations with a change to their queue on its way. It can outlive a
    /// visit.
    queueing: HashSet<String>,
    /// Messages a server refused. A draft may still wait for one of them.
    declined: HashSet<String>,
}

/// The conversation on screen.
#[derive(Default)]
struct Open {
    id: Option<String>,
    /// Its latest turn, which is what a reply answers.
    head: Option<Thread>,
    failure: Option<Failure>,
    queue: queue::State,
    /// The remote turn being stopped, and why that failed.
    stopping: Option<String>,
    stop_failure: Option<Failure>,
}

#[derive(Default)]
struct Menus {
    project: SelectState,
    host: SelectState,
    location: SelectState,
    agent: SelectState,
    account: SelectState,
    effort: SelectState,
    model: SelectState,
    access: SelectState,
}

/// The field someone is typing in: the message, or a prompt that waits.
pub fn typing(app: &App, tx: &rune::Tx) -> Option<String> {
    let view = app.features.composer.open.queue.view.as_ref();
    let waiting = view.into_iter().flat_map(|view| &view.items);
    waiting
        .map(|item| format!("queue-editor-{}", item.queue_id))
        .chain(["composer-text".into()])
        .find(|key| tx.focus_within(key))
}

/// How many prompts wait in the open conversation.
pub fn waiting(app: &App) -> usize {
    let view = &app.features.composer.open.queue.view;
    view.as_ref().map_or(0, |view| view.items.len())
}

impl State {
    pub fn settled(&mut self) {
        super::clear(&mut self.open.queue.change_failure);
        super::clear(&mut self.open.stop_failure);
    }

    /// Drop everything loaded from a server. Drafts, edits to queued prompts
    /// and undelivered steers stay in memory under that server's name, and
    /// [`drafts::open`] shows them only when the same server is back.
    pub fn forget(&mut self) {
        let mut drafts = std::mem::take(&mut self.drafts);
        drafts.interrupt();
        *self = Self {
            drafts,
            declined: std::mem::take(&mut self.declined),
            ..Self::default()
        };
    }

    /// Drop what was typed for the last server from memory. Its file keeps it
    /// for when that server is back.
    pub fn leave(&mut self) {
        let mut drafts = std::mem::take(&mut self.drafts);
        drafts.leave();
        *self = Self {
            drafts,
            declined: std::mem::take(&mut self.declined),
            ..Self::default()
        };
    }
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    drafts::open(app);
    settle(app);
    match &app.route {
        Route::New => load_devices(app),
        Route::Thread(_) => {
            follow(app);
            let project = head(app).and_then(|head| head.project_id.clone());
            if hint.touches(project.as_deref()) {
                load(app);
            }
        }
        Route::Settings(_) => {}
    }
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    drafts::open(app);
    let moved = follow(app);
    match &app.route {
        Route::New => load_devices(app),
        Route::Thread(_) if moved => load(app),
        Route::Thread(_) | Route::Settings(_) => {}
    }
}

/// Track the conversation on screen. Returns whether it's a new one.
fn follow(app: &mut App) -> bool {
    let id = app.thread_id().map(str::to_owned);
    let state = &mut app.features.composer;
    if let (Some(id), true) = (&id, state.drafts.loaded) {
        // The editor needs somewhere to write.
        state.drafts.at(&Place::Thread(id.clone()));
    }
    if state.open.id == id {
        return false;
    }
    state.open = Open {
        id,
        ..Open::default()
    };
    state.thread_gate.reset();
    true
}

/// The open conversation with its latest turn.
fn head(app: &App) -> Option<&Thread> {
    let own = app.features.composer.open.head.as_ref();
    own.filter(|head| app.thread_id() == Some(&head.thread_id))
        .or_else(|| app.thread())
}

/// Read the latest turn, then the queue that follows it.
fn load(app: &mut App) {
    let Some(id) = app.thread_id().map(str::to_owned) else {
        return;
    };
    let Some(ticket) = app.features.composer.thread_gate.begin() else {
        return;
    };
    let input = ThreadQuery {
        thread_id: id,
        before: None,
        limit: Some(1),
    };
    app.load(THREAD_READ, input, None, move |app, result| {
        let state = &mut app.features.composer;
        let Some(again) = state.thread_gate.finish(ticket) else {
            return;
        };
        match result {
            Ok(Snapshot { thread, items, .. }) => {
                let id = &thread.thread_id;
                let kept = app.features.composer.drafts.steers.get(id);
                let kept = kept.into_iter().flatten().map(|steer| &steer.id);
                let seen: Vec<_> = kept
                    .filter(|steer| crate::features::transcript::has(app, id, steer))
                    .cloned()
                    .collect();
                let state = &mut app.features.composer;
                // A delivered steer becomes an item with the same ID, even
                // when a later steer hides its status.
                let had = |steer: &drafts::Steer| {
                    seen.contains(&steer.id) || items.iter().any(|i| i.item_id == steer.id)
                };
                let changed = state.drafts.drop_steers(&thread.thread_id, had);
                state.open.head = Some(thread);
                state.open.failure = None;
                if changed {
                    drafts::touch(app);
                }
            }
            Err(failure) => state.open.failure = Some(failure),
        }
        queue::load(app);
        if again {
            load(app);
        }
    });
}

/// Paired devices, for starting work on one of them.
fn load_devices(app: &mut App) {
    if !app.allows(REMOTE_THREAD_START, None) || !app.allows(DEVICE_LIST, None) {
        return;
    }
    let Some(ticket) = app.features.composer.device_gate.begin() else {
        return;
    };
    app.read(DEVICE_LIST, EMPTY, None, move |app, result| {
        let state = &mut app.features.composer;
        let Some(again) = state.device_gate.finish(ticket) else {
            return;
        };
        match result {
            Ok(Devices {
                device_id, devices, ..
            }) => {
                state.devices = devices
                    .into_iter()
                    .filter(|device| device.device_id != device_id)
                    .collect();
                state.devices_listed = true;
                state.devices_failure = None;
            }
            // Without the list, only this device is offered.
            Err(failure) => state.devices_failure = Some(failure),
        }
        if again {
            load_devices(app);
        }
    });
}

/// The project chosen for a new conversation, when it runs on this device.
pub fn project(app: &App) -> Option<&str> {
    let start = &app.features.composer.drafts.new.start;
    let id = start.project.as_deref().filter(|_| start.host.is_none())?;
    app.project(id).map(|project| project.project_id.as_str())
}

/// The recovery list confirmed this request. Clear the draft it came from, and
/// open the conversation if it began one. Returns whether there was one.
pub fn settled(app: &mut App, item: &Prepared, value: &Value) -> bool {
    let request_id = &item.request_id;
    if drafts::current(app).is_none() {
        return false;
    }
    let drafts = &mut app.features.composer.drafts;
    let ours = |draft: &Draft| {
        let pending = draft.pending.as_ref();
        pending.is_some_and(|pending| pending.request_id == *request_id)
    };
    let place = if ours(&drafts.new) {
        Place::New
    } else if let Some((id, _)) = drafts.threads.iter().find(|(_, draft)| ours(draft)) {
        Place::Thread(id.clone())
    } else {
        return false;
    };
    let draft = drafts.at(&place);
    let Some(message) = draft.pending.take() else {
        return false;
    };
    // Someone who chose another project or device writes about something else.
    let input = item.value().unwrap_or_default();
    let command = input.get("command").unwrap_or(&input);
    let same = command["projectId"].as_str() == draft.start.project.as_deref()
        && input["ownerId"].as_str() == draft.start.host.as_deref();
    let goes_on = draft.confirmed(&message) && same;
    if place == Place::New {
        send::spent(app);
    }
    drafts::touch(app);
    let id = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_owned);
    match place {
        Place::New => {
            let here = goes_on && app.route == Route::New;
            if let Some(thread) = id("threadId").filter(|_| here) {
                carry(app, &Place::New, &thread);
                app.open_thread(thread);
            }
        }
        Place::Thread(thread) => {
            if let Some(steer) = id("steerId") {
                queue::steered(app, thread, steer, message.text);
            } else if let Some(queued) = id("queueId") {
                drafts::queued(app, queued);
            }
        }
    }
    true
}

/// Move what was typed and attached to another conversation, unless it has a
/// draft.
pub fn carry(app: &mut App, from: &Place, to: &str) {
    let drafts = &mut app.features.composer.drafts;
    let draft = drafts.at(from);
    let empty = draft.edit.text.is_empty() && draft.files.is_empty();
    if empty || draft.pending.is_some() || draft.sending.is_some() {
        return;
    }
    let edit = std::mem::take(&mut draft.edit);
    let files = std::mem::take(&mut draft.files);
    let place = Place::Thread(to.to_owned());
    let next = drafts.at(&place);
    if next.is_empty() {
        (next.edit, next.files) = (edit, files);
    } else {
        let draft = drafts.at(from);
        (draft.edit, draft.files) = (edit, files);
    }
    drafts::touch(app);
}

/// Recognize a message whose draft wasn't saved again after it was sent. The
/// command is written first, so a crash in between leaves only that.
fn adopt(app: &mut App) -> bool {
    let mut changed = false;
    for entry in &app.unresolved {
        let Some((thread, message)) = said(&entry.item) else {
            continue;
        };
        let drafts = &mut app.features.composer.drafts;
        let draft = match &thread {
            None => &mut drafts.new,
            Some(id) => match drafts.threads.get_mut(id) {
                Some(draft) => draft,
                None => continue,
            },
        };
        let ours = !message.text.is_empty() && draft.since(&message).is_some();
        if draft.pending.is_none() && draft.sending.is_none() && ours {
            draft.doubt(message);
            changed = true;
        }
    }
    changed
}

/// The conversation and message in a saved command, if it's one of ours.
fn said(item: &Prepared) -> Option<(Option<String>, Pending)> {
    let method = item.method.as_str();
    let remote = [REMOTE_THREAD_START.name(), REMOTE_TURN_START.name()].contains(&method);
    let here = [
        THREAD_START.name(),
        TURN_START.name(),
        TURN_STEER.name(),
        QUEUE_ADD.name(),
    ];
    if !remote && !here.contains(&method) {
        return None;
    }
    let body: Value = serde_json::from_str(item.body()).ok()?;
    let input = if remote { &body["command"] } else { &body };
    let files = input["attachmentIds"].as_array().into_iter().flatten();
    Some((
        input["threadId"].as_str().map(Into::into),
        Pending {
            request_id: item.request_id.clone(),
            label: item.label.clone(),
            text: input["prompt"].as_str()?.into(),
            files: files.filter_map(Value::as_str).map(Into::into).collect(),
            tracked: false,
        },
    ))
}

/// Give back drafts whose uncertain message was declined, or that the person
/// checked. [`settled`] already cleared the confirmed ones.
fn settle(app: &mut App) {
    if drafts::current(app).is_none() {
        return;
    }
    let mut changed = adopt(app);
    let drafts = &mut app.features.composer.drafts;
    for draft in std::iter::once(&mut drafts.new).chain(drafts.threads.values_mut()) {
        let Some(pending) = &mut draft.pending else {
            continue;
        };
        if app.features.composer.declined.contains(&pending.request_id) {
            draft.settle();
            changed = true;
            continue;
        }
        let waiting = app
            .unresolved
            .iter()
            .any(|entry| entry.item.request_id == pending.request_id);
        if waiting {
            pending.tracked = true;
        } else if pending.tracked {
            draft.settle();
            changed = true;
        }
    }
    if changed {
        drafts::touch(app);
    }
}

/// The server refused this message, so it can be sent again.
pub fn declined(app: &mut App, request_id: &str) {
    // Its draft may not be read yet, or belong to another server.
    let declined = &mut app.features.composer.declined;
    declined.insert(request_id.to_owned());
    settle(app);
}

/// The project of a conversation, as far as the app knows. The inner value is
/// none for one without a project.
pub fn project_of(app: &App, thread_id: &str) -> Option<Option<String>> {
    let own = app.features.composer.open.head.as_ref();
    let own = own.filter(|head| head.thread_id == thread_id);
    let mut all = app.shared.threads.iter();
    let thread = own.or_else(|| all.find(|thread| thread.thread_id == thread_id))?;
    Some(thread.project_id.clone())
}

/// Whether the connected server's drafts are read.
pub fn ready(app: &App) -> bool {
    drafts::current(app).is_some()
}

/// Whether this queued prompt is being edited.
pub fn edits(app: &App, prompt: &str) -> bool {
    let mut edits = app.features.composer.drafts.edits.values();
    edits.any(|edits| edits.contains_key(prompt))
}

/// The words typed for a conversation and not sent.
pub fn words(app: &App, thread_id: &str) -> String {
    let draft = app.features.composer.drafts.threads.get(thread_id);
    draft.map_or_else(String::new, |draft| draft.edit.text.clone())
}

/// The words typed for a new conversation.
#[cfg(test)]
pub fn new_words(app: &App) -> &str {
    &app.features.composer.drafts.new.edit.text
}

/// The page for starting a conversation.
pub fn new_thread(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    new::page(app, k, cx, layer)
}

/// The reply box under an open conversation.
pub fn view(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    reply::view(app, k, cx, layer)
}

/// Typed text that only this window holds. Usually none, since drafts are
/// saved as they're written.
pub fn unsaved(app: &App) -> Vec<String> {
    app.features.composer.drafts.unsaved()
}
