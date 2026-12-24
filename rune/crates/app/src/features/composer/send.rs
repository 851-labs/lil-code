//! Send a draft: upload what isn't uploaded yet, then make one request.
//! Every step is a separate command. A failure at any step keeps the draft.

use super::{
    drafts::{self, Draft, Pending, Place},
    files::{self, File, Progress},
    load, parts, queue,
};
use crate::{App, Route, app::Confirm, features::accounts::InspectedModel};
use lil_rune_core::{
    Failure, fresh_id,
    protocol::{
        Access, Ack, Cancel, QueueAdd, QueueReceipt, Receipt, Remote, StartThread, StartTurn,
        SteerReceipt, SteerTurn,
        methods::{
            ATTACHMENT_UPLOAD, QUEUE_ADD, REMOTE_THREAD_START, REMOTE_TURN_CANCEL,
            REMOTE_TURN_START, THREAD_START, TURN_START, TURN_STEER,
        },
    },
};
use std::path::PathBuf;

const MAX_PROMPT: usize = 128 << 10;

/// What a press does, frozen as it looked on screen.
#[derive(Clone)]
pub enum Act {
    Start {
        /// The request ID and attachments are filled in when it's sent.
        input: Box<StartThread>,
        host: Option<String>,
    },
    Reply {
        /// The latest turn the person was looking at.
        head: String,
        access: Access,
        /// Set when another device runs this conversation.
        owner: Option<String>,
    },
    Steer {
        turn: String,
    },
    Queue {
        turn: String,
    },
}

#[derive(Clone)]
pub struct Plan {
    pub place: Place,
    pub project: Option<String>,
    /// Names the action in the recovery list.
    pub label: String,
    pub act: Act,
}

/// Why this message can't be sent anywhere. Empty for an empty draft, which
/// needs no explanation.
pub fn problem(
    draft: &Draft,
    agent: Option<&str>,
    model: Option<&InspectedModel>,
    project: Option<&str>,
) -> Option<String> {
    let text = &draft.edit.text;
    if text.trim().is_empty() {
        return Some(String::new());
    }
    if text.len() > MAX_PROMPT {
        return Some(format!(
            "This message is {} KB. Messages can be up to 128 KB.",
            text.len().div_ceil(1024)
        ));
    }
    if draft.files.is_empty() {
        return None;
    }
    if project.is_none() {
        return Some("Files need a project. Choose one or remove the files.".into());
    }
    if !draft.files.iter().any(|file| file.media.image()) {
        return None;
    }
    if agent.is_some_and(|agent| agent != "codex") {
        return Some("Images need Codex. Remove them or choose a Codex conversation.".into());
    }
    let reads = model.is_none_or(|model| {
        model.input_modalities.is_empty() || model.input_modalities.iter().any(|m| m == "image")
    });
    (!reads).then(|| "This model can’t read images. Remove them or choose another model.".into())
}

/// Send, asking first when an earlier attempt may have worked.
pub fn press(app: &mut App, plan: Plan) {
    let draft = app.features.composer.drafts.at(&plan.place);
    if draft.sending.is_some() {
        return app.notify("The last message is still being sent. Yours stays here until then.");
    }
    let Some(first) = draft.pending.as_ref().map(|p| p.request_id.clone()) else {
        return begin(app, plan);
    };
    app.ask(Confirm {
        title: "Send this again?".into(),
        body: "The last attempt may have worked. Check the conversation first. Sending again could do the same work twice.".into(),
        action: "Send again".into(),
        danger: false,
        run: Box::new(move |app| {
            let draft = app.features.composer.drafts.at(&plan.place);
            // It may have been confirmed while the question was open.
            if draft.pending.as_ref().is_none_or(|p| p.request_id != first) {
                return app.notify("The first attempt was settled. Check it before sending again.");
            }
            if supersede(app, &first) {
                app.features.composer.drafts.at(&plan.place).pending = None;
                begin(app, plan);
            }
        }),
    });
}

/// Give up an earlier attempt before a new one replaces it. Otherwise both
/// could be sent. Returns false while that attempt is being retried.
pub fn supersede(app: &mut App, request_id: &str) -> bool {
    let retrying = app
        .unresolved
        .iter()
        .any(|entry| entry.item.request_id == request_id && entry.retrying);
    if retrying {
        app.notify("The first attempt is being retried. Wait for its result.");
    } else {
        app.dismiss(request_id);
    }
    !retrying
}

fn begin(app: &mut App, plan: Plan) {
    let draft = app.features.composer.drafts.at(&plan.place);
    draft.failure = None;
    draft.refused.clear();
    draft.begin();
    step(app, plan);
}

fn step(app: &mut App, plan: Plan) {
    let draft = app.features.composer.drafts.at(&plan.place);
    let total = draft.files.len();
    let next = plan.project.as_deref().and_then(|project| {
        draft
            .files
            .iter()
            .position(|file| file.uploaded_to(project).is_none())
    });
    let (Some(at), Some(project)) = (next, plan.project.clone()) else {
        return deliver(app, plan);
    };
    let words = if total == 1 {
        "Uploading…".into()
    } else {
        format!("Uploading {} of {total}…", at + 1)
    };
    if let Some(sending) = &mut draft.sending {
        sending.step = words;
    }
    let file = &mut draft.files[at];
    file.progress = Progress::Uploading;
    let request_id = fresh_id();
    let input = file.upload(request_id.clone(), &project);
    let (id, label) = (file.id, format!("Upload “{}”", file.name));
    let target = project.clone();
    app.send(
        ATTACHMENT_UPLOAD,
        input,
        Some(&target),
        label,
        move |app, result| {
            let draft = app.features.composer.drafts.at(&plan.place);
            let Some(file) = draft.files.iter_mut().find(|file| file.id == id) else {
                draft.stop();
                return;
            };
            match result {
                Ok(receipt) => {
                    file.progress = Progress::Idle;
                    file.uploaded = Some(files::Uploaded {
                        project,
                        id: receipt.attachment_id,
                    });
                    let settled = file.unconfirmed.take();
                    if let Some(request) = settled {
                        app.dismiss(&request);
                    }
                    drafts::touch(app);
                    step(app, plan);
                }
                Err(failure) => {
                    let earlier = if failure.uncertain() {
                        file.unconfirmed.replace(request_id)
                    } else {
                        None
                    };
                    file.progress = Progress::Failed(failure.clone());
                    draft.stop();
                    if let Some(request) = earlier {
                        app.dismiss(&request);
                    }
                    drafts::touch(app);
                    if !here(app, &plan.place) {
                        app.missed(&plan.label, &failure);
                    }
                }
            }
        },
    );
}

fn deliver(app: &mut App, plan: Plan) {
    let request_id = fresh_id();
    let draft = app.features.composer.drafts.at(&plan.place);
    let ids: Vec<String> = plan
        .project
        .as_deref()
        .map(|project| {
            draft
                .files
                .iter()
                .filter_map(|file| file.uploaded_to(project).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let Some(sending) = &mut draft.sending else {
        return;
    };
    let prompt = sending.text.clone();
    let pending = Pending {
        request_id: request_id.clone(),
        label: plan.label.clone(),
        text: prompt.clone(),
        files: ids.clone(),
        tracked: false,
    };
    sending.step = "Sending…".into();
    sending.message = Some(pending);
    drafts::touch(app);
    drafts::save(app);
    let (project, label) = (plan.project.clone(), plan.label.clone());
    let project = project.as_deref();
    match (plan.act.clone(), plan.place.clone()) {
        (Act::Start { input, host }, _) => {
            let command = StartThread {
                request_id,
                prompt,
                attachment_ids: ids,
                ..*input
            };
            let remote = host.is_some();
            let done = move |app: &mut App, result: Result<Receipt, Failure>| {
                if let Some(receipt) = finish(app, &plan, result) {
                    started(app, receipt.thread_id, receipt.turn_id, remote);
                }
            };
            match host {
                Some(owner_id) => {
                    let input = Remote { owner_id, command };
                    app.send(REMOTE_THREAD_START, input, None, label, done);
                }
                None => app.send(THREAD_START, command, project, label, done),
            }
        }
        (
            Act::Reply {
                head,
                access,
                owner,
            },
            Place::Thread(thread_id),
        ) => {
            let command = StartTurn {
                request_id,
                thread_id,
                access: Some(access),
                expected_head_turn_id: Some(head),
                prompt,
                attachment_ids: ids,
            };
            let done = move |app: &mut App, result: Result<Receipt, Failure>| {
                finish(app, &plan, result);
            };
            match owner {
                Some(owner_id) => {
                    let input = Remote { owner_id, command };
                    app.send(REMOTE_TURN_START, input, None, label, done);
                }
                None => app.send(TURN_START, command, project, label, done),
            }
        }
        (Act::Steer { turn }, Place::Thread(thread_id)) => {
            let words = prompt.clone();
            let thread = thread_id.clone();
            let input = SteerTurn {
                request_id,
                thread_id,
                turn_id: turn,
                prompt,
            };
            app.send(
                TURN_STEER,
                input,
                project,
                label,
                move |app, result: Result<SteerReceipt, _>| {
                    if let Some(receipt) = finish(app, &plan, result) {
                        queue::steered(app, thread, receipt.steer_id, words);
                    }
                },
            );
        }
        (Act::Queue { turn }, Place::Thread(thread_id)) => {
            let input = QueueAdd {
                request_id,
                thread_id,
                turn_id: turn,
                prompt,
                attachment_ids: ids,
            };
            app.send(
                QUEUE_ADD,
                input,
                project,
                label,
                move |app, result: Result<QueueReceipt, _>| {
                    if let Some(receipt) = finish(app, &plan, result) {
                        drafts::queued(app, receipt.queue_id);
                    }
                },
            );
        }
        // Only a new conversation has no thread, and only `Start` begins one.
        (_, Place::New) => drop(app.features.composer.drafts.new.stop()),
    }
}

fn here(app: &App, place: &Place) -> bool {
    match place {
        Place::New => app.route == Route::New,
        Place::Thread(id) => app.thread_id() == Some(id),
    }
}

/// Spending on a key is chosen again for each conversation.
pub fn spent(app: &mut App) {
    let start = &mut app.features.composer.drafts.new.start;
    let mut accounts = app.shared.accounts.iter();
    // One that isn't known yet could be such a key.
    let known = accounts.find(|account| Some(&account.account_id) == start.account.as_ref());
    if known.is_none_or(parts::billed) {
        start.account = None;
    }
}

/// Clear the draft on success and keep it otherwise.
fn finish<T>(app: &mut App, plan: &Plan, result: Result<T, Failure>) -> Option<T> {
    let draft = app.features.composer.drafts.at(&plan.place);
    let value = match result {
        Ok(value) => {
            let sending = draft.sending.take();
            if let Some(message) = &sending.and_then(|sending| sending.message) {
                draft.sent(message);
                if plan.place == Place::New {
                    spent(app);
                }
            }
            Some(value)
        }
        Err(failure) => {
            let sending = draft.stop();
            if failure.uncertain()
                && let Some(sent) = sending
            {
                draft.doubt(Pending {
                    tracked: true,
                    ..sent
                });
            }
            draft.failure = Some(failure.clone());
            if !here(app, &plan.place) {
                app.missed(&plan.label, &failure);
            }
            None
        }
    };
    drafts::touch(app);
    // The conversation moved either way. A stale draft needs its new head.
    load(app);
    value
}

fn started(app: &mut App, thread: String, turn: String, remote: bool) {
    if remote {
        app.notify("Started on the other device. It appears here once it syncs.");
    }
    if app.route == Route::New {
        // What was written meanwhile goes on there.
        super::carry(app, &Place::New, &thread);
        app.open_thread(thread);
        app.features.transcript.expect(turn);
        // Typing meant for another field mustn't end up in a message.
        app.follow = Some(("composer-text".into(), &["composer-box"]));
    } else if !remote {
        app.notify("The conversation started.");
    }
}

/// Stop a turn that another device runs.
pub fn stop(app: &mut App, owner_id: String, thread_id: String, turn_id: String) {
    app.pass("composer-stop", "composer-text");
    let open = &mut app.features.composer.open;
    open.stopping = Some(turn_id.clone());
    open.stop_failure = None;
    let input = Remote {
        owner_id,
        command: Cancel {
            request_id: fresh_id(),
            thread_id: thread_id.clone(),
            turn_id,
        },
    };
    app.send(
        REMOTE_TURN_CANCEL,
        input,
        None,
        "Stop the turn on the other device",
        move |app, result: Result<Ack, _>| {
            let open = &mut app.features.composer.open;
            if open.id.as_ref() != Some(&thread_id) {
                if let Err(failure) = result {
                    app.missed("Stop the turn on the other device", &failure);
                }
                return;
            }
            if let Err(failure) = result {
                open.stopping = None;
                open.stop_failure = Some(failure);
            }
            load(app);
        },
    );
}

/// Read picked or dropped files away from the window's thread.
pub fn attach(app: &mut App, place: Place, paths: Vec<PathBuf>) {
    // Reading a few more than fit is enough to say which don't.
    let read = tokio::task::spawn_blocking;
    let work = async move {
        read(move || {
            paths
                .iter()
                .take(files::MAX_FILES * 2)
                .map(|path| File::read(path))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default()
    };
    let server = app.api.as_ref().map(|api| api.device_id().to_owned());
    app.link.run(work, move |app: &mut App, found| {
        // Files picked for one server never land in another's draft.
        if app.api.as_ref().map(|api| api.device_id()) == server.as_deref() {
            take(app, &place, found);
        }
    });
}

/// Add checked files to a draft and list the ones that don't fit.
pub fn take(app: &mut App, place: &Place, found: Vec<Result<File, String>>) {
    let draft = app.features.composer.drafts.at(place);
    if draft.sending.is_some() {
        // They weren't on screen when Send was pressed.
        return app.notify("Files weren’t attached, because the message was already being sent.");
    }
    draft.refused = found
        .into_iter()
        .filter_map(|file| {
            file.and_then(|file| files::add(&mut draft.files, file))
                .err()
        })
        .collect();
    drafts::touch(app);
}
