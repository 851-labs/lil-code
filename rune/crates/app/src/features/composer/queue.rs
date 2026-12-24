//! Prompts waiting behind the current turn, and what became of a steer.

use super::{
    drafts::{self, Place},
    head, parts,
};
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure, Gate, fresh_id,
    model::{Activity, Open, Thread},
    protocol::{
        Ack, QueueItem, QueueQuery, QueueRemove, QueueResume, QueueUpdate, Receipt, SteerStatus,
        methods::{Method, QUEUE_LIST, QUEUE_REMOVE, QUEUE_RESUME, QUEUE_UPDATE},
    },
};
use rune::{El, TextEdit, col, row, text};
use rune_kit::{ButtonVariant, Callout, Kit, TextArea, glyphs};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[derive(Default)]
pub struct State {
    pub view: Option<View>,
    gate: Gate,
    failure: Option<Failure>,
    editing: Option<Editing>,
    /// One change at a time, since each depends on the order before it.
    busy: bool,
    change_failure: Option<Failure>,
    /// The last steer sent from here, kept until the agent takes it.
    pub steered: Option<(String, String)>,
}

struct Editing {
    id: String,
    edit: TextEdit,
}

/// `queue.list`, keeping a steering status this build doesn't know.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub turn_id: String,
    pub items: Vec<QueueItem>,
    pub paused_reason: Option<String>,
    pub steering: Option<Steering>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Steering {
    steer_id: String,
    turn_id: String,
    status: Open<SteerStatus>,
}

/// Only the device that runs a conversation has its queue.
pub fn load(app: &mut App) {
    let Some(thread) = head(app) else { return };
    let (id, project) = (thread.thread_id.clone(), thread.project_id.clone());
    if !app.owns(thread) || !app.allows(QUEUE_LIST, project.as_deref()) {
        return;
    }
    let Some(ticket) = app.features.composer.open.queue.gate.begin() else {
        return;
    };
    let input = QueueQuery {
        thread_id: id.clone(),
    };
    app.load(QUEUE_LIST, input, project.as_deref(), move |app, result| {
        let open = &mut app.features.composer.open;
        // Another conversation has a gate of its own.
        if open.id.as_ref() != Some(&id) {
            return;
        }
        let state = &mut open.queue;
        let Some(again) = state.gate.finish(ticket) else {
            return;
        };
        match result {
            Ok(view) => {
                state.take(view);
                state.failure = None;
            }
            // A reader without run access can't see this queue at all.
            Err(failure) if failure.is("forbidden") => {
                state.view = None;
                state.failure = None;
            }
            Err(failure) => state.failure = Some(failure),
        }
        if again {
            load(app);
        }
    });
}

impl State {
    fn take(&mut self, view: View) {
        let applied = view.steering.as_ref().is_some_and(|steering| {
            matches!(steering.status, Open::Known(SteerStatus::Applied))
                && self
                    .steered
                    .as_ref()
                    .is_some_and(|(id, _)| *id == steering.steer_id)
        });
        if applied {
            self.steered = None;
        }
        self.view = Some(view);
    }

    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn waiting(&self) -> usize {
        self.view.as_ref().map_or(0, |view| view.items.len())
    }
}

/// Make one change to the queue, then read it again whatever happened.
fn change<I, O>(
    app: &mut App,
    method: Method<I, O>,
    input: I,
    label: &str,
    done: impl FnOnce(&mut App) + Send + 'static,
) where
    I: Serialize + Send + Sync + 'static,
    O: DeserializeOwned + Send + 'static,
{
    let Some(id) = app.thread_id().map(str::to_owned) else {
        return;
    };
    let project = head(app).and_then(|thread| thread.project_id.clone());
    let state = &mut app.features.composer.open.queue;
    if std::mem::replace(&mut state.busy, true) {
        return;
    }
    state.change_failure = None;
    app.send(
        method,
        input,
        project.as_deref(),
        label,
        move |app, result: Result<O, Failure>| {
            let open = &mut app.features.composer.open;
            if open.id != Some(id) {
                return;
            }
            open.queue.busy = false;
            match result {
                Ok(_) => done(app),
                Err(failure) => open.queue.change_failure = Some(failure),
            }
            super::load(app);
        },
    );
}

fn update(app: &mut App, input: QueueUpdate, label: &str, close: bool) {
    change::<_, Ack>(app, QUEUE_UPDATE, input, label, move |app| {
        if close {
            app.features.composer.open.queue.editing = None;
        }
    });
}

fn save_edit(app: &mut App, thread_id: String) {
    let Some(editing) = &app.features.composer.open.queue.editing else {
        return;
    };
    if editing.edit.text.trim().is_empty() {
        return;
    }
    let input = QueueUpdate {
        request_id: fresh_id(),
        thread_id,
        queue_id: editing.id.clone(),
        prompt: Some(editing.edit.text.clone()),
        attachment_ids: None,
        position: None,
    };
    update(app, input, "Edit a queued prompt", true);
}

/// Return words to the draft, after anything already there.
fn put_back(app: &mut App, thread: String, words: &str) {
    let draft = app.features.composer.drafts.at(&Place::Thread(thread));
    let mut text = draft.edit.text.trim_end().to_owned();
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(words);
    draft.edit.amend_text(text);
    drafts::touch(app);
}

/// Why the queue stopped, in words. An unfamiliar reason keeps its name.
fn paused(reason: &str) -> String {
    let words = match reason {
        "steer_interrupted" => "The last steer may not have reached the agent.",
        "restart" => "The server restarted.",
        "failed" => "The last turn failed.",
        "cancelled" => "The last turn was stopped.",
        "interrupted" => "The last turn was interrupted.",
        "reauth_required" => "The account needs to sign in again.",
        "forbidden" => "The sender no longer has access.",
        "stale_queue" => "The conversation changed after this was added.",
        "busy" => "Something else is using this checkout.",
        other => return format!("The queue is paused ({other})."),
    };
    words.into()
}

pub fn view(app: &App, k: &Kit, thread: &Thread) -> Option<El> {
    let state = &app.features.composer.open.queue;
    let mut all = col().key("queue").w_full().gap(8.0);
    let mut any = false;
    if let Some(steer) = steering(app, k, thread) {
        all = all.child(steer);
        any = true;
    }
    if let Some(view) = state.view.as_ref().filter(|view| !view.items.is_empty()) {
        all = all.child(list(app, k, thread, view));
        any = true;
    }
    if let Some(orphan) = orphan(app, k, thread) {
        all = all.child(orphan);
        any = true;
    }
    for (key, failure) in [
        ("queue-failure", &state.failure),
        ("queue-change-failure", &state.change_failure),
    ] {
        let Some(failure) = failure else { continue };
        all = all.child(ui::failure(k, failure).key(key));
        any = true;
    }
    any.then_some(all)
}

fn list(app: &App, k: &Kit, thread: &Thread, view: &View) -> El {
    let count = view.items.len();
    let mut head = row().w_full().items_center().gap(8.0).child(
        text(if count == 1 {
            "1 prompt in the queue".to_owned()
        } else {
            format!("{count} prompts in the queue")
        })
        .font(k.ty.small_medium)
        .color(k.c.text_muted)
        .grow(1.0)
        .shrink()
        .truncate(),
    );
    if view.paused_reason.is_some() {
        head = head.child(resume(app, k, thread, view));
    }
    let mut rows = col().key("queue-items").w_full();
    for item in &view.items {
        rows = rows.child(line(app, k, thread, item, count));
    }
    let mut card = col()
        .key("queue-card")
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .role("group")
        .label("Queue")
        .child(head);
    if let Some(reason) = &view.paused_reason {
        card = card.child(
            text(format!(
                "Paused. {} Look at the last turn, then resume or remove what’s waiting.",
                paused(reason)
            ))
            .font(k.ty.small)
            .color(k.c.text_base)
            .w_full()
            .wrap()
            .key("queue-paused")
            .role("status"),
        );
    }
    card.child(
        rows.max_h(176.0)
            .scroll(rune::ScrollSpec::default())
            .label("Queued prompts"),
    )
}

/// The sender of a queued prompt or the owner may change it.
fn may_change(app: &App, item: &QueueItem) -> bool {
    parts::owner(app) || app.features.composer.drafts.queued.contains(&item.queue_id)
}

fn resume(app: &App, k: &Kit, thread: &Thread, view: &View) -> El {
    let state = &app.features.composer.open.queue;
    let first = view.items.first();
    let ready = first.is_some_and(|item| may_change(app, item))
        && thread.status.activity() == Activity::Finished
        && view.turn_id == thread.turn_id
        && !state.busy
        && app.allows(QUEUE_RESUME, thread.project_id.as_deref());
    let input = first.map(|item| {
        (
            thread.thread_id.clone(),
            view.turn_id.clone(),
            item.queue_id.clone(),
        )
    });
    ui::button(
        k,
        "queue-resume",
        "Resume queue",
        ButtonVariant::Neutral,
        ready,
        move |app, _| {
            let Some((thread_id, turn_id, queue_id)) = input.clone() else {
                return;
            };
            let input = QueueResume {
                request_id: fresh_id(),
                thread_id,
                turn_id,
                queue_id,
            };
            change::<_, Receipt>(app, QUEUE_RESUME, input, "Resume the queue", |_| {});
        },
    )
}

fn line(app: &App, k: &Kit, thread: &Thread, item: &QueueItem, count: usize) -> El {
    let state = &app.features.composer.open.queue;
    let id = item.queue_id.clone();
    let key = |name: &str| format!("queue-{name}-{id}");
    let position = item.position;
    let number = text(position.to_string())
        .font(k.ty.small_medium)
        .color(k.c.text_faint)
        .w(18.0);
    if let Some(editing) = state.editing.as_ref().filter(|edit| edit.id == id) {
        return row()
            .key(key("edit"))
            .w_full()
            .py(4.0)
            .gap(6.0)
            .items_start()
            .child(number.pt(8.0))
            .child(editor(app, k, thread, editing));
    }
    let project = thread.project_id.as_deref();
    let mine = may_change(app, item);
    let edit = mine && !state.busy && app.allows(QUEUE_UPDATE, project);
    let remove = mine && !state.busy && app.allows(QUEUE_REMOVE, project);
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(
        text(first_line(&item.prompt))
            .font(k.ty.ui)
            .color(k.c.text_base)
            .w_full()
            .truncate(),
    );
    let mut notes = vec![];
    match item.attachment_ids.len() {
        0 => {}
        1 => notes.push("1 file".to_owned()),
        files => notes.push(format!("{files} files")),
    }
    if !mine {
        notes.push("Only its sender or the owner can change this.".into());
    }
    if !notes.is_empty() {
        words = words.child(
            text(notes.join(" · "))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w_full()
                .truncate(),
        );
    }
    let shift = |to: usize| {
        let (thread_id, queue_id) = (thread.thread_id.clone(), id.clone());
        move |app: &mut App, _: &mut rune::Tx| {
            let input = QueueUpdate {
                request_id: fresh_id(),
                thread_id: thread_id.clone(),
                queue_id: queue_id.clone(),
                prompt: None,
                attachment_ids: None,
                position: Some(to),
            };
            update(app, input, "Move a queued prompt", false);
        }
    };
    let (start_id, start_text) = (id.clone(), item.prompt.clone());
    let (remove_thread, remove_id) = (thread.thread_id.clone(), id.clone());
    let mut actions = row().items_center().gap(2.0);
    if count > 1 {
        actions = actions
            .child(parts::tool(
                k,
                &key("up"),
                &glyphs::CHEVRON_UP,
                &format!("Move prompt {position} up"),
                edit && position > 1,
                shift(position.saturating_sub(1)),
            ))
            .child(parts::tool(
                k,
                &key("down"),
                &glyphs::CHEVRON_DOWN,
                &format!("Move prompt {position} down"),
                edit && position < count,
                shift(position + 1),
            ));
    }
    actions = actions
        .child(parts::tool(
            k,
            &key("start-edit"),
            &parts::PENCIL,
            &format!("Edit prompt {position}"),
            edit,
            move |app, _| {
                app.features.composer.open.queue.editing = Some(Editing {
                    id: start_id.clone(),
                    edit: TextEdit::new(start_text.clone()),
                });
            },
        ))
        .child(parts::tool(
            k,
            &key("remove"),
            &glyphs::CLOSE,
            &format!("Remove prompt {position}"),
            remove,
            move |app, _| {
                let (thread_id, queue_id) = (remove_thread.clone(), remove_id.clone());
                app.ask(Confirm {
                    title: "Remove this prompt?".into(),
                    body: "It leaves the queue and won’t run.".into(),
                    action: "Remove".into(),
                    danger: true,
                    run: Box::new(move |app| {
                        let input = QueueRemove {
                            request_id: fresh_id(),
                            thread_id,
                            queue_id,
                        };
                        change::<_, Ack>(
                            app,
                            QUEUE_REMOVE,
                            input,
                            "Remove a queued prompt",
                            |_| {},
                        );
                    }),
                });
            },
        ));
    row()
        .key(key("item"))
        .w_full()
        .min_h(32.0)
        .py(2.0)
        .gap(6.0)
        .items_center()
        .role("group")
        .label(format!("Prompt {position}: {}", first_line(&item.prompt)))
        .child(number)
        .child(words)
        .child(actions)
}

fn editor(app: &App, k: &Kit, thread: &Thread, editing: &Editing) -> El {
    let state = &app.features.composer.open.queue;
    let (submit, save) = (thread.thread_id.clone(), thread.thread_id.clone());
    let ready = !state.busy && !editing.edit.text.trim().is_empty();
    col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .child(
            TextArea::new(&editing.edit)
                .auto_grow(1, 4)
                .width(None)
                .label("Queued prompt")
                .read_only(state.busy)
                .on_edit_opt(|app: &mut App| {
                    let editing = app.features.composer.open.queue.editing.as_mut()?;
                    Some(&mut editing.edit)
                })
                .on_submit(move |app: &mut App, _: &mut rune::Tx| save_edit(app, submit.clone()))
                .build(k)
                .key("queue-editor")
                .w_full(),
        )
        .child(
            row()
                .gap(6.0)
                .child(ui::button(
                    k,
                    "queue-save",
                    "Save",
                    ButtonVariant::Neutral,
                    ready,
                    move |app, _| save_edit(app, save.clone()),
                ))
                .child(ui::button(
                    k,
                    "queue-cancel",
                    "Cancel",
                    ButtonVariant::Ghost,
                    !state.busy,
                    |app, _| app.features.composer.open.queue.editing = None,
                )),
        )
}

/// An edit whose prompt already started. Its words are worth keeping.
fn orphan(app: &App, k: &Kit, thread: &Thread) -> Option<El> {
    let state = &app.features.composer.open.queue;
    let editing = state.editing.as_ref()?;
    let view = state.view.as_ref()?;
    if view.items.iter().any(|item| item.queue_id == editing.id) {
        return None;
    }
    let thread = thread.thread_id.clone();
    Some(
        Callout::info()
            .title("That prompt left the queue")
            .description("Your edit wasn’t saved. Move it to your draft to use it.")
            .child(
                row()
                    .gap(8.0)
                    .child(ui::button(
                        k,
                        "queue-orphan-keep",
                        "Move to draft",
                        ButtonVariant::Neutral,
                        true,
                        move |app, _| {
                            if let Some(editing) = app.features.composer.open.queue.editing.take() {
                                put_back(app, thread.clone(), &editing.edit.text);
                            }
                        },
                    ))
                    .child(ui::button(
                        k,
                        "queue-orphan-drop",
                        "Discard edit",
                        ButtonVariant::Ghost,
                        true,
                        |app, _| app.features.composer.open.queue.editing = None,
                    )),
            )
            .build(k)
            .key("queue-orphan"),
    )
}

/// What became of the last steer. Accepting one doesn't mean the agent saw it.
fn steering(app: &App, k: &Kit, thread: &Thread) -> Option<El> {
    let state = &app.features.composer.open.queue;
    let steer = state.view.as_ref()?.steering.as_ref()?;
    if steer.turn_id != thread.turn_id {
        return None;
    }
    let active = thread.status.activity() == Activity::Active;
    let words = match &steer.status {
        Open::Known(SteerStatus::Pending | SteerStatus::Sending) => {
            "Steering. The agent hasn’t taken your message yet.".to_owned()
        }
        Open::Known(SteerStatus::Applied) if active => "The agent has your last steer.".into(),
        Open::Known(SteerStatus::Applied) => return None,
        Open::Known(SteerStatus::Rejected) => {
            "The agent didn’t take your last steer. Send it again or queue it.".into()
        }
        Open::Known(SteerStatus::Interrupted) => {
            "Your last steer may not have reached the agent. Check the reply before repeating it."
                .into()
        }
        Open::Unknown(name) => format!("Your last steer has an unknown status ({name})."),
    };
    let mut line = row()
        .key("steering")
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            text(words)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap()
                .role("status"),
        );
    let lost = matches!(
        steer.status,
        Open::Known(SteerStatus::Rejected | SteerStatus::Interrupted)
    );
    let ours = state
        .steered
        .as_ref()
        .is_some_and(|(id, _)| *id == steer.steer_id);
    if lost && ours {
        let thread = thread.thread_id.clone();
        line = line.child(ui::button(
            k,
            "steer-back",
            "Put it back",
            ButtonVariant::Ghost,
            true,
            move |app, _| {
                if let Some((_, words)) = app.features.composer.open.queue.steered.take() {
                    put_back(app, thread.clone(), &words);
                }
            },
        ));
    }
    Some(line)
}

fn first_line(prompt: &str) -> String {
    let line = prompt
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    line.trim().chars().take(200).collect()
}
