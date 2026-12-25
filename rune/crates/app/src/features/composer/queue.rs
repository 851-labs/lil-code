//! Prompts waiting behind the current turn, and what became of a steer.

use super::{
    drafts::{self, Edit, Place, Steer},
    head, parts, send,
};
use crate::ui::Says as _;
use crate::{App, app::Confirm, ui, ui::visible};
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
    pub(super) change_failure: Option<Failure>,
    /// The prompt that shows all its words.
    whole: Option<String>,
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
                state.failure = None;
                let before = state.view.replace(view);
                reconcile(app, &id);
                left(app, &id, before);
            }
            // A reader without run access can't see this queue at all.
            Err(failure) if failure.is("forbidden") => {
                state.view = None;
                state.failure = None;
                // Nor say what became of a steer.
                let steers = app.features.composer.drafts.steers.get_mut(&id);
                for steer in steers.into_iter().flatten() {
                    steer.checked = true;
                }
            }
            Err(failure) => state.failure = Some(failure),
        }
        if again {
            load(app);
        }
    });
}

/// Let go of edits and steers that the queue shows have arrived.
fn reconcile(app: &mut App, thread: &str) {
    let state = &mut app.features.composer;
    let Some(view) = &state.open.queue.view else {
        return;
    };
    let mut changed = false;
    let mut proven = vec![];
    let mut renewed = false;
    for item in &view.items {
        let edit = state.drafts.edit(thread, &item.queue_id);
        // Nothing was typed yet, so show what would be changed now.
        if let Some(edit) = edit.filter(|edit| !edit.typed && edit.outdated(&item.prompt)) {
            edit.edit = TextEdit::new(item.prompt.clone());
            edit.from.clone_from(&item.prompt);
            renewed = true;
        }
        let landed = state
            .drafts
            .edit(thread, &item.queue_id)
            .is_some_and(|edit| edit.maybe_saved && edit.edit.text == item.prompt);
        if landed {
            let edit = state.drafts.drop_edit(thread, &item.queue_id);
            proven.extend(edit.and_then(|edit| edit.request));
            changed = true;
        }
    }
    let applied = view
        .steering
        .as_ref()
        .filter(|steering| steering.status == Open::Known(SteerStatus::Applied));
    if let Some(applied) = applied {
        changed |= state
            .drafts
            .drop_steers(thread, |steer| steer.id == applied.steer_id);
    }
    for steer in state.drafts.steers.get_mut(thread).into_iter().flatten() {
        steer.checked = true;
    }
    if renewed {
        let words = "The prompt you’re editing was changed elsewhere. This is what it says now.";
        app.say.push(words.into());
    }
    // Its reply may be lost, but the queue shows it happened.
    for request in proven {
        app.checked(&request);
    }
    if changed {
        drafts::touch(app);
    }
}

/// The server took a steer. Keep its words until the agent has them.
pub fn steered(app: &mut App, thread: String, id: String, text: String) {
    let state = &mut app.features.composer;
    if state.open.id.as_ref() == Some(&thread) {
        // A read already under way can't know about it.
        state.open.queue.gate.reset();
    }
    state.drafts.steers.entry(thread).or_default().push(Steer {
        id,
        text,
        checked: false,
    });
    drafts::touch(app);
    super::load(app);
}

impl State {
    /// Forget what the queue said, and let nothing replace it.
    #[cfg(test)]
    pub fn stall(&mut self) {
        self.gate.reset();
        assert!(self.gate.begin().is_some());
        self.view = None;
    }

    pub fn waiting(&self) -> usize {
        self.view.as_ref().map_or(0, |view| view.items.len())
    }
}

/// Whether a change to the open conversation's queue is on its way. There's one
/// at a time, since each depends on the order before it.
pub fn busy(app: &App) -> bool {
    let queueing = &app.features.composer.queueing;
    app.thread_id().is_some_and(|id| queueing.contains(id))
}

/// Make one change to the queue, then read it again whatever happened. `done`
/// runs even when another conversation is open by then.
fn change<I, O>(
    app: &mut App,
    method: Method<I, O>,
    input: I,
    label: &str,
    done: impl FnOnce(&mut App, Option<&Failure>) + Send + 'static,
) where
    I: Serialize + Send + Sync + 'static,
    O: DeserializeOwned + Send + 'static,
{
    let Some(id) = app.thread_id().map(str::to_owned) else {
        return;
    };
    let project = head(app).and_then(|thread| thread.project_id.clone());
    let state = &mut app.features.composer;
    if !state.queueing.insert(id.clone()) {
        return app
            .notify("Another change to the queue is on its way, so nothing was done. Try again.");
    }
    state.open.queue.change_failure = None;
    let label: String = label.into();
    let what = label.clone();
    app.send(
        method,
        input,
        project.as_deref(),
        label,
        move |app, result: Result<O, Failure>| {
            done(app, result.as_ref().err());
            app.features.composer.queueing.remove(&id);
            let open = &mut app.features.composer.open;
            if open.id != Some(id) {
                if let Err(failure) = result {
                    app.missed(&what, &failure);
                }
                return;
            }
            open.queue.change_failure = result.err();
            super::load(app);
        },
    );
}

fn start_edit(app: &mut App, thread: &str, item: &str, words: &str) {
    let edits = &mut app.features.composer.drafts.edits;
    let edits = edits.entry(thread.to_owned()).or_default();
    edits.entry(item.to_owned()).or_insert_with(|| Edit {
        edit: TextEdit::new(words),
        from: words.to_owned(),
        ..Edit::default()
    });
}

/// Return to the row's Edit button once the editor has closed.
fn back(tx: &mut rune::Tx, item: &str) {
    tx.focus_when_shown(format!("queue-start-edit-{item}"), true);
}

fn drop_edit(app: &mut App, thread: &str, item: &str) -> Option<Edit> {
    let edit = app.features.composer.drafts.drop_edit(thread, item);
    drafts::touch(app);
    edit
}

fn save_edit(app: &mut App, thread: &str, item: &str) {
    let state = &mut app.features.composer;
    if state.queueing.contains(thread) {
        return;
    }
    let Some(edit) = state.drafts.edit(thread, item) else {
        return;
    };
    let words = edit.edit.text.clone();
    if words.trim().is_empty() {
        return;
    }
    let view = state.open.queue.view.as_ref();
    let now = view.and_then(|view| view.items.iter().find(|now| now.queue_id == item));
    if let Some(now) = now.filter(|now| edit.outdated(&now.prompt)) {
        let now = now.prompt.clone();
        return ask_replace(app, thread, item, now);
    }
    // Retrying an older save later would undo this one.
    let earlier = edit.request.clone();
    if earlier.is_some_and(|request| !send::supersede(app, &request)) {
        return;
    }
    app.pass(
        format!("queue-edit-{item}"),
        format!("queue-start-edit-{item}"),
    );
    let request = fresh_id();
    if let Some(edit) = app.features.composer.drafts.edit(thread, item) {
        edit.request = Some(request.clone());
        edit.maybe_saved = true;
        edit.sent = Some(words.clone());
    }
    drafts::touch(app);
    let input = QueueUpdate {
        request_id: request.clone(),
        thread_id: thread.to_owned(),
        queue_id: item.to_owned(),
        prompt: Some(words.clone()),
        attachment_ids: None,
        position: None,
    };
    let (thread, item) = (thread.to_owned(), item.to_owned());
    let done = move |app: &mut App, failure: Option<&Failure>| {
        let drafts = &mut app.features.composer.drafts;
        let Some(edit) = drafts.edit(&thread, &item) else {
            return;
        };
        if edit.request.as_ref() != Some(&request) {
            return;
        }
        match failure {
            // Words typed since then are still an edit.
            None if edit.edit.text == words => {
                drop_edit(app, &thread, &item);
            }
            Some(failure) if failure.uncertain() => {}
            _ => {
                // The editor stays, so go on there.
                let within: &[&str] = &["composer-box"];
                app.follow = Some((format!("queue-editor-{item}"), within));
                let drafts = &mut app.features.composer.drafts;
                let Some(edit) = drafts.edit(&thread, &item) else {
                    return;
                };
                edit.request = None;
                edit.maybe_saved = false;
                let sent = edit.sent.take();
                if let Some(sent) = sent.filter(|_| failure.is_none()) {
                    edit.from = sent;
                }
                drafts::touch(app);
            }
        }
    };
    change::<_, Ack>(app, QUEUE_UPDATE, input, "Edit a queued prompt", done);
}

/// Someone changed the prompt after this edit began. Saving would undo that, so
/// show their words first.
fn ask_replace(app: &mut App, thread: &str, item: &str, now: String) {
    let (thread, item) = (thread.to_owned(), item.to_owned());
    app.ask(Confirm {
        title: "Replace the newer words?".into(),
        body: format!(
            "This prompt was changed elsewhere after you began. Your edit would replace all of it. It says now:\n\n{}",
            visible(&now)
        ),
        action: "Replace".into(),
        danger: true,
        run: Box::new(move |app| {
            if let Some(edit) = app.features.composer.drafts.edit(&thread, &item) {
                edit.from = now;
            }
            save_edit(app, &thread, &item);
            // Saving hands focus on only from the editor, and it's still in
            // the question.
            app.focus = Some(format!("queue-start-edit-{item}"));
        }),
    });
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
        "checkout_unavailable" => "The folder this works in was moved, replaced or removed.",
        "agent_unavailable" => "The agent isn’t set up on the computer that runs this.",
        "resume_unavailable" => {
            "The agent has no session to go on from. Retry the last turn, or start a new conversation."
        }
        "network_disabled" => "Agents can’t use the network on the computer that runs this.",
        "account_mismatch" => "The account changed after this was added.",
        "untrusted" => "The project isn’t trusted on the computer that runs this.",
        other => return format!("The queue is paused ({other})."),
    };
    words.into()
}

/// Whether the last turn shows what went wrong. Unfamiliar reasons may be
/// about it too.
fn about_a_turn(reason: &str) -> bool {
    !matches!(
        reason,
        "reauth_required"
            | "forbidden"
            | "busy"
            | "checkout_unavailable"
            | "agent_unavailable"
            | "network_disabled"
            | "account_mismatch"
            | "untrusted"
    )
}

pub fn view(app: &App, k: &Kit, thread: &Thread, tall: bool) -> Option<El> {
    let state = &app.features.composer.open.queue;
    let mut all = col().key("queue").w_full().gap(8.0);
    let mut any = false;
    for steer in steering(app, k, thread) {
        all = all.child(steer);
        any = true;
    }
    if let Some(view) = state.view.as_ref().filter(|view| !view.items.is_empty()) {
        all = all.child(list(app, k, thread, view, tall));
        any = true;
    }
    for orphan in orphans(app, k, thread) {
        all = all.child(orphan);
        any = true;
    }
    let list = state.failure.as_ref();
    let list = list.filter(|failure| !app.bannered(failure));
    for (key, failure) in [
        ("queue-failure", list),
        ("queue-change-failure", state.change_failure.as_ref()),
    ] {
        let Some(failure) = failure else { continue };
        all = all.child(ui::failure(k, failure).key(key));
        any = true;
    }
    any.then_some(all)
}

fn list(app: &App, k: &Kit, thread: &Thread, view: &View, tall: bool) -> El {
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
                "Paused. {} {} resume or remove what’s waiting.",
                paused(reason),
                if about_a_turn(reason) {
                    "Look at the last turn, then"
                } else {
                    "When that’s sorted out,"
                }
            ))
            .font(k.ty.small)
            .color(k.c.text_base)
            .w_full()
            .wrap_anywhere()
            .key("queue-paused")
            .role("status"),
        );
    }
    let rows = rows.px(1.0).label("Queued prompts");
    if !tall {
        // It scrolls with the message box. Focus reveals what it lands on only
        // in the nearest scroller.
        return card.child(rows);
    }
    card.child(
        rows.max_h(176.0)
            .scroll(rune::ScrollSpec::default())
            .scroll_margin(ui::ROOM),
    )
    .on_focus_within_change(|_: &mut App, within, tx: &mut rune::Tx| {
        if within {
            // The card in the page, and the control in the card.
            let here = tx.focused().map(str::to_owned);
            tx.scroll_into_view("queue-card");
            if let Some(here) = here {
                tx.scroll_into_view(here);
            }
        }
    })
}

/// The sender of a queued prompt or the owner may change it.
fn may_change(app: &App, item: &QueueItem) -> bool {
    parts::owner(app) || app.features.composer.drafts.queued.contains(&item.queue_id)
}

fn resume(app: &App, k: &Kit, thread: &Thread, view: &View) -> El {
    let first = view.items.first();
    let ready = first.is_some_and(|item| may_change(app, item))
        && thread.status.activity() == Activity::Finished
        && view.turn_id == thread.turn_id
        && !busy(app)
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
            change::<_, Receipt>(
                app,
                QUEUE_RESUME,
                input,
                "Resume the queue",
                |app, failure| {
                    if failure.is_none() {
                        app.follow = Some(("composer-text".into(), &["queue-resume"]));
                    }
                },
            );
        },
    )
}

fn line(app: &App, k: &Kit, thread: &Thread, item: &QueueItem, count: usize) -> El {
    let id = item.queue_id.clone();
    let key = |name: &str| format!("queue-{name}-{id}");
    let position = item.position;
    let number = text(position.to_string())
        .font(k.ty.small_medium)
        .color(k.c.text_muted)
        .w(18.0);
    let editing = app.features.composer.drafts.edits.get(&thread.thread_id);
    if let Some(edit) = editing.and_then(|edits| edits.get(&id)) {
        return row()
            .key(key("edit"))
            .w_full()
            .py(4.0)
            .gap(6.0)
            .items_start()
            .child(number.pt(8.0))
            .child(editor(app, k, thread, item, edit));
    }
    let project = thread.project_id.as_deref();
    let mine = may_change(app, item);
    // Not while busy, but these stay enabled then so they keep keyboard focus.
    // Only one change is ever sent at a time.
    let edit = mine && app.allows(QUEUE_UPDATE, project);
    let remove = mine && !busy(app) && app.allows(QUEUE_REMOVE, project);
    let whole = app.features.composer.open.queue.whole.as_ref() == Some(&id);
    let first = first_line(&item.prompt);
    // One line may still be too long for the panel.
    let long = whole || first.ends_with('…') || first.chars().count() > 12;
    let prompt = if whole {
        let all = text(ui::visible(item.prompt.trim()))
            .font(k.ty.ui)
            .color(k.c.text_base)
            .w_full()
            .wrap_anywhere()
            .selectable(true);
        let label = format!("All of prompt {position}");
        let more = app.overflow.contains("queue-whole");
        col()
            .w_full()
            .gap(4.0)
            .child(ui::overflowing(
                app,
                k,
                "queue-whole",
                &label,
                (20.0, 140.0),
                all,
            ))
            .children(more.then(|| ui::more(k)))
    } else {
        text(first.clone())
            .font(k.ty.ui)
            .color(k.c.text_base)
            .w_full()
            .truncate()
    };
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(prompt);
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
                .wrap_anywhere(),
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
            change::<_, Ack>(
                app,
                QUEUE_UPDATE,
                input,
                "Move a queued prompt",
                move |app, failure| {
                    if failure.is_none() {
                        app.say.push(format!("Moved to place {to}"));
                    }
                },
            );
        }
    };
    let (start_thread, start_id) = (thread.thread_id.clone(), id.clone());
    let start_text = item.prompt.clone();
    let (remove_thread, remove_id) = (thread.thread_id.clone(), id.clone());
    let (files_thread, files_id) = (thread.thread_id.clone(), id.clone());
    let files = !item.attachment_ids.is_empty();
    let mut actions = row().items_center().gap(2.0);
    if long {
        let (glyph, label) = if whole {
            (&glyphs::EYE_OFF, "Show less of prompt")
        } else {
            (&glyphs::EYE, "Show all of prompt")
        };
        let shown = id.clone();
        actions = actions.child(parts::tool(
            k,
            &key("whole"),
            glyph,
            &format!("{label} {position}"),
            true,
            move |app, _| {
                app.overflow.remove("queue-whole");
                let queue = &mut app.features.composer.open.queue;
                queue.whole = (!whole).then(|| shown.clone());
            },
        ));
    }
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
            move |app, tx| {
                start_edit(app, &start_thread, &start_id, &start_text);
                tx.focus_when_shown(format!("queue-editor-{start_id}"), true);
            },
        ))
        .children(files.then(|| {
            parts::tool(
                k,
                &key("remove-files"),
                &parts::UNCLIP,
                &format!("Remove files from prompt {position}"),
                edit,
                move |app, _| ask_files(app, files_thread.clone(), files_id.clone()),
            )
        }))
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
                        app.focus = Some("composer-text".into());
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
                            |_, _| {},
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
        .label(format!("Prompt {position}: {first}"))
        .child(number)
        .child(words)
        .child(actions.key("actions"))
}

/// The words stay in the queue without what was attached to them.
fn ask_files(app: &mut App, thread_id: String, queue_id: String) {
    app.ask(Confirm {
        title: "Remove the files from this prompt?".into(),
        body: "The prompt stays in the queue and runs without them. To attach them again, write the prompt again.".into(),
        action: "Remove files".into(),
        danger: true,
        run: Box::new(move |app| {
            app.focus = Some("composer-text".into());
            let input = QueueUpdate {
                request_id: fresh_id(),
                thread_id,
                queue_id,
                prompt: None,
                attachment_ids: Some(vec![]),
                position: None,
            };
            change::<_, Ack>(
                app,
                QUEUE_UPDATE,
                input,
                "Remove files from a queued prompt",
                |_, _| {},
            );
        }),
    });
}

fn editor(app: &App, k: &Kit, thread: &Thread, item: &QueueItem, edit: &Edit) -> El {
    let position = item.position;
    let ready = !busy(app)
        && !edit.edit.text.trim().is_empty()
        && may_change(app, item)
        && app.allows(QUEUE_UPDATE, thread.project_id.as_deref());
    let at = (thread.thread_id.clone(), item.queue_id.clone());
    let (typing, typed, submit, save, cancel, escape) = (
        at.clone(),
        at.clone(),
        at.clone(),
        at.clone(),
        at.clone(),
        at,
    );
    let id = &item.queue_id;
    col()
        .key(format!("queue-edit-{id}"))
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .child(ui::area(
            TextArea::new(&edit.edit)
                .auto_grow(1, 4)
                .width(None)
                .label(format!("Queued prompt {position}"))
                .read_only(busy(app))
                .on_edit_opt(move |app: &mut App| {
                    let edit = app.features.composer.drafts.edit(&typing.0, &typing.1)?;
                    Some(&mut edit.edit)
                })
                .on_change(move |app: &mut App, _: &mut rune::Tx| {
                    if let Some(edit) = app.features.composer.drafts.edit(&typed.0, &typed.1) {
                        edit.typed = true;
                        edit.maybe_saved = false;
                    }
                    drafts::touch(app);
                })
                .on_submit(move |app: &mut App, _: &mut rune::Tx| {
                    if ready {
                        save_edit(app, &submit.0, &submit.1);
                    }
                })
                .on_key(
                    move |app: &mut App, key: &rune::KeyEvent, tx: &mut rune::Tx| {
                        if key.key != rune::Key::Escape {
                            return false;
                        }
                        if busy(app) {
                            return true;
                        }
                        let edit = app.features.composer.drafts.edit(&escape.0, &escape.1);
                        if edit.is_some_and(|edit| edit.typed) {
                            // Words go only when asked to, and whoever types on
                            // mustn't press a button.
                            app.say.push("Not saved. Save or cancel this edit.".into());
                        } else {
                            drop_edit(app, &escape.0, &escape.1);
                            back(tx, &escape.1);
                        }
                        true
                    },
                )
                .build(k)
                .w_full(),
            format!("queue-editor-{id}"),
        ))
        .children(edit.outdated(&item.prompt).then(|| {
            let words = "This prompt was changed elsewhere after you began. Save shows its words now and asks before replacing them.";
            ui::note(k, words)
                .key(format!("queue-newer-{id}"))
                .role("status")
        }))
        .child(
            row()
                .gap(6.0)
                .child(
                    ui::button(
                        k,
                        &format!("queue-save-{id}"),
                        "Save",
                        ButtonVariant::Neutral,
                        ready,
                        move |app, _| save_edit(app, &save.0, &save.1),
                    )
                    .label(format!("Save prompt {position}")),
                )
                .child(
                    ui::button(
                        k,
                        &format!("queue-cancel-{id}"),
                        "Cancel",
                        ButtonVariant::Ghost,
                        !busy(app),
                        move |app, tx| {
                            drop_edit(app, &cancel.0, &cancel.1);
                            back(tx, &cancel.1);
                        },
                    )
                    .label(format!("Cancel editing prompt {position}")),
                ),
        )
}

/// Whether words can go back to this conversation's draft now.
fn draft_open(app: &App, thread: &str) -> bool {
    let draft = app.features.composer.drafts.threads.get(thread);
    draft.is_none_or(|draft| draft.sending.is_none())
}

/// Two choices for words that didn't get where they were going.
fn choices(
    k: &Kit,
    keep: (&str, &str, bool, impl Fn(&mut App) + 'static),
    drop: (&str, &str, impl Fn(&mut App) + 'static),
) -> El {
    let (keep_key, keep_name, enabled, keep) = keep;
    let (drop_key, drop_name, drop) = drop;
    let (kept, dropped) = (keep_key.to_owned(), drop_key.to_owned());
    row()
        .gap(8.0)
        .child(ui::button(
            k,
            keep_key,
            keep_name,
            ButtonVariant::Neutral,
            enabled,
            move |app, _| {
                app.pass(&kept, "composer-text");
                keep(app);
            },
        ))
        .child(ui::button(
            k,
            drop_key,
            drop_name,
            ButtonVariant::Ghost,
            true,
            move |app, _| {
                app.pass(&dropped, "composer-text");
                drop(app);
            },
        ))
}

/// Say so when a prompt leaves the queue while someone edits it.
fn left(app: &mut App, thread: &str, before: Option<View>) {
    let state = &app.features.composer;
    let (Some(before), Some(now)) = (before, &state.open.queue.view) else {
        return;
    };
    let edits = state.drafts.edits.get(thread);
    let gone = |item: &&QueueItem| {
        edits
            .and_then(|edits| edits.get(&item.queue_id))
            .is_some_and(|edit| edit.typed)
            && !now.items.iter().any(|left| left.queue_id == item.queue_id)
    };
    if before.items.iter().any(|item| gone(&item)) {
        let words = "That prompt left the queue. Your edit is kept above the message.";
        app.say.push(words.into());
    }
}

/// Edits whose prompt already started or was removed. The words are worth
/// keeping.
fn orphans(app: &App, k: &Kit, thread: &Thread) -> Vec<El> {
    let state = &app.features.composer;
    let (Some(view), Some(edits)) = (
        &state.open.queue.view,
        state.drafts.edits.get(&thread.thread_id),
    ) else {
        return vec![];
    };
    let gone = edits
        .iter()
        .filter(|(id, edit)| edit.typed && !view.items.iter().any(|item| item.queue_id == **id));
    gone.map(|(id, edit)| {
        let (keep, drop) = (
            (thread.thread_id.clone(), id.clone()),
            (thread.thread_id.clone(), id.clone()),
        );
        let why = if edit.maybe_saved {
            "Your edit may not have been saved in time:"
        } else {
            "Your edit wasn’t saved:"
        };
        Callout::info()
            .wrap_anywhere()
            .says(
                "That prompt left the queue",
                format!("{why} “{}”", first_line(&edit.edit.text)),
            )
            .child(choices(
                k,
                (
                    &format!("queue-orphan-keep-{id}"),
                    "Move to draft",
                    draft_open(app, &thread.thread_id),
                    move |app| {
                        if let Some(edit) = drop_edit(app, &keep.0, &keep.1) {
                            put_back(app, keep.0.clone(), &edit.edit.text);
                        }
                    },
                ),
                (
                    &format!("queue-orphan-drop-{id}"),
                    "Discard edit",
                    move |app| {
                        drop_edit(app, &drop.0, &drop.1);
                    },
                ),
            ))
            .build(k)
            .key(format!("queue-orphan-{id}"))
            .role("status")
    })
    .collect()
}

/// What became of each steer sent from here, and of the last one by anyone.
fn steering(app: &App, k: &Kit, thread: &Thread) -> Vec<El> {
    let state = &app.features.composer;
    let last = state.open.queue.view.as_ref();
    let last = last.and_then(|view| view.steering.as_ref());
    let kept = state.drafts.steers.get(&thread.thread_id);
    let kept: &[Steer] = kept.map_or(&[], Vec::as_slice);
    let mut all = vec![];
    // One that became a message arrived, even if later turns hid its status.
    let had = |steer: &&Steer| crate::features::transcript::has(app, &thread.thread_id, &steer.id);
    for steer in kept.iter().filter(|steer| !had(steer)) {
        let status = last.filter(|last| last.steer_id == steer.id);
        let line = match status.map(|last| &last.status) {
            Some(Open::Known(
                SteerStatus::Pending | SteerStatus::Sending | SteerStatus::Applied,
            )) => progress(k, "Steering. The agent hasn’t taken your message yet."),
            _ if !steer.checked => progress(k, "Checking whether the agent has your steer."),
            Some(Open::Known(SteerStatus::Rejected)) => {
                undelivered(app, k, thread, steer, "The agent didn’t take your steer")
            }
            Some(Open::Known(SteerStatus::Interrupted)) | None => undelivered(
                app,
                k,
                thread,
                steer,
                "Your steer may not have reached the agent",
            ),
            Some(Open::Unknown(name)) => undelivered(
                app,
                k,
                thread,
                steer,
                &format!("Your steer has an unknown status ({})", ui::visible(name)),
            ),
        };
        all.push(line.key(format!("steering-{}", steer.id)));
    }
    let Some(last) = last else { return all };
    if last.turn_id != thread.turn_id || kept.iter().any(|steer| steer.id == last.steer_id) {
        return all;
    }
    // Someone else's, or one of ours that arrived.
    let words = match &last.status {
        Open::Known(SteerStatus::Pending | SteerStatus::Sending) => {
            "Steering. The agent hasn’t taken the message yet.".to_owned()
        }
        Open::Known(SteerStatus::Applied) => {
            if thread.status.activity() != Activity::Active {
                return all;
            }
            "The agent has the last steer.".into()
        }
        Open::Known(SteerStatus::Rejected) => "The agent didn’t take the last steer.".into(),
        Open::Known(SteerStatus::Interrupted) => {
            "The last steer may not have reached the agent.".into()
        }
        Open::Unknown(name) => format!(
            "The last steer has an unknown status ({}).",
            ui::visible(name)
        ),
    };
    all.push(progress(k, &words).key("steering"));
    all
}

fn progress(k: &Kit, words: &str) -> El {
    text(words.to_owned())
        .font(k.ty.small)
        .color(k.c.text_muted)
        .w_full()
        .wrap_anywhere()
        .role("status")
}

/// A steer to send again or drop. It's never sent again by itself.
fn undelivered(app: &App, k: &Kit, thread: &Thread, steer: &Steer, title: &str) -> El {
    let (keep, drop) = (
        (thread.thread_id.clone(), steer.id.clone()),
        (thread.thread_id.clone(), steer.id.clone()),
    );
    let words = steer.text.clone();
    let forget = |app: &mut App, thread: &str, id: &str| {
        let drafts = &mut app.features.composer.drafts;
        let had = drafts.drop_steers(thread, |steer| steer.id == id);
        drafts::touch(app);
        had
    };
    Callout::warning()
        .wrap_anywhere()
        .says(
            title,
            format!(
                "Check the conversation before repeating it: “{}”",
                first_line(&steer.text)
            ),
        )
        .child(choices(
            k,
            (
                &format!("steer-back-{}", steer.id),
                "Put it back",
                draft_open(app, &thread.thread_id),
                move |app| {
                    if forget(app, &keep.0, &keep.1) {
                        put_back(app, keep.0.clone(), &words);
                    }
                },
            ),
            (
                &format!("steer-drop-{}", steer.id),
                "Discard steer",
                move |app| {
                    forget(app, &drop.0, &drop.1);
                },
            ),
        ))
        .build(k)
        .role("status")
}

fn first_line(prompt: &str) -> String {
    let line = prompt
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let line: String = line.trim().chars().take(200).collect();
    let more = if line == prompt.trim() { "" } else { " …" };
    ui::visible(&line) + more
}
