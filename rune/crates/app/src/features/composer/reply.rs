//! The reply box. What it offers depends on the turn on screen: a reply when
//! it's finished, a steer or a queued prompt while it runs, and Stop when
//! another device is running it.

use super::{
    drafts::{self, Draft, Place},
    head,
    parts::{self, Editor, Pick, Press},
    queue,
    send::{self, Act, Plan},
};
use crate::{App, features::accounts, ui};
use lil_rune_core::{
    model::{Activity, Open, Thread},
    protocol::{
        Access, Status,
        methods::{QUEUE_ADD, REMOTE_TURN_CANCEL, REMOTE_TURN_START, TURN_START, TURN_STEER},
    },
};
use rune::{Cx, El, col, row, text};
use rune_kit::{ButtonVariant, Kit, SelectOption};

const MAX_QUEUE: usize = 32;
/// The narrowest conversation that also has room to say what Return does.
const HINT_MIN: f32 = 480.0;

/// What the box can do now.
#[derive(Default)]
struct Offer {
    /// The main button and what Return does.
    main: Option<(&'static str, Act)>,
    /// A second choice while a turn runs.
    other: Option<(&'static str, Act)>,
    /// Why nothing, or less, is offered.
    note: Option<String>,
}

pub fn view(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let Some(id) = app.thread_id() else {
        return col();
    };
    let frame = |body: El| {
        row()
            .key("composer")
            .w_full()
            .justify_center()
            .px(16.0)
            .pt(8.0)
            .pb(12.0)
            .child(body.grow(1.0).shrink().min_w(0.0).max_w(760.0))
    };
    let Some(drafts) = drafts::current(app) else {
        return frame(ui::loading(k, "Loading your draft"));
    };
    let place = Place::Thread(id.to_owned());
    let blank = Draft::default();
    let draft = drafts.get(&place).unwrap_or(&blank);
    let Some(thread) = head(app) else {
        return frame(unread(app, k, place, draft));
    };
    if let Some(words) = closed(thread) {
        return frame(ui::note(k, words).key("composer-closed").role("status"));
    }
    let mut body = col().w_full().gap(8.0);
    body = body
        .children(queue::view(app, k, thread, cx.window_height() >= 640.0))
        .children(parts::problems(app, k, &place, draft));
    if let Some(failure) = &app.features.composer.open.stop_failure {
        body = body.child(ui::folder_failure(k, failure).key("composer-stop-failed"));
    }
    frame(body.child(reply(app, k, layer, thread, place, draft)))
}

/// Conversations that never take another message.
fn closed(thread: &Thread) -> Option<&'static str> {
    if thread.imported.is_some() {
        return Some(
            "Imported history can’t be continued. Start a new conversation to keep working.",
        );
    }
    thread.parent.as_ref().map(|_| {
        "Another agent started this conversation, and it takes one turn. Reply in the original instead."
    })
}

/// The conversation isn't readable yet. Writing is still possible.
fn unread(app: &App, k: &Kit, place: Place, draft: &Draft) -> El {
    let failure = app.features.composer.open.failure.as_ref();
    let mut body = col().w_full().gap(8.0);
    body = match failure {
        Some(failure) if failure.is("not_found") => body.child(
            ui::note(
                k,
                "This conversation isn’t on this device yet. It appears once the devices sync.",
            )
            .role("status"),
        ),
        Some(failure) if app.bannered(failure) => body,
        Some(failure) => body.child(ui::folder_failure(k, failure)),
        None => body,
    };
    let actions = vec![parts::primary(
        k,
        draft,
        "Send",
        ButtonVariant::Contrast,
        None,
    )];
    body.child(parts::editor(
        app,
        k,
        Editor {
            place,
            draft,
            label: "Message",
            placeholder: "Write a reply",
            rows: (2, 8),
            project: None,
            submit: None,
            controls: vec![],
            actions,
        },
    ))
}

/// The access a reply sends. Only the owner may change it, so anyone else
/// repeats what the conversation has.
fn access(app: &App, thread: &Thread, draft: &Draft) -> Option<Access> {
    if thread.project_id.is_none() {
        Some(Access::None)
    } else if parts::owner(app) {
        Some(draft.access)
    } else {
        thread.access.known()
    }
}

fn offer(app: &App, thread: &Thread, draft: &Draft) -> Offer {
    let project = thread.project_id.as_deref();
    let blocked = |note: String| Offer {
        note: Some(note),
        ..Offer::default()
    };
    let owner = (!app.owns(thread)).then(|| thread.owner_id.clone());
    if let Open::Unknown(name) = &thread.status {
        return blocked(format!(
            "This app doesn’t know the status “{name}”. Update it before replying."
        ));
    }
    let active = thread.status.activity() == Activity::Active;
    if let Some(owner) = &owner {
        let device = parts::device_name(owner);
        let remote = app
            .api
            .as_ref()
            .is_some_and(|api| api.has_capability("remoteCommands"));
        if !remote || !app.allows(REMOTE_TURN_START, None) {
            return blocked(format!("{device} runs this conversation. Reply there."));
        }
        if active {
            return blocked(format!(
                "{device} is working. You can reply when this turn ends."
            ));
        }
    }
    if !active {
        if owner.is_none() && !app.allows(TURN_START, project) {
            return blocked("This connection can read this conversation but not reply.".into());
        }
        if app.features.composer.open.queue.waiting() > 0 {
            return blocked("Resume or remove the waiting prompts before you reply.".into());
        }
        let Some(access) = access(app, thread, draft) else {
            return blocked("This app doesn’t know this conversation’s access. Update it.".into());
        };
        return Offer {
            main: Some((
                "Send",
                Act::Reply {
                    head: thread.turn_id.clone(),
                    access,
                    owner,
                },
            )),
            ..Offer::default()
        };
    }
    if thread.status == Open::Known(Status::Stopping) {
        return blocked("This turn is stopping. You can reply in a moment.".into());
    }
    let turn = thread.turn_id.clone();
    let steers = matches!(thread.agent.as_str(), "fake" | "codex")
        && thread.status == Open::Known(Status::Running)
        && app
            .api
            .as_ref()
            .is_some_and(|api| api.has_capability("turnSteer"))
        && app.allows(TURN_STEER, project);
    let steer =
        (steers && draft.files.is_empty()).then(|| ("Steer", Act::Steer { turn: turn.clone() }));
    let full = app.features.composer.open.queue.waiting() >= MAX_QUEUE;
    let queue =
        (app.allows(QUEUE_ADD, project) && !full).then_some(("Add to queue", Act::Queue { turn }));
    let note = if full && steer.is_none() {
        Some("The queue is full. Remove a prompt to add another.".into())
    } else if steers && !draft.files.is_empty() {
        Some("Steering can’t carry files, so this goes to the queue.".into())
    } else if steer.is_none() && queue.is_none() {
        Some("This connection can’t send to a running turn.".into())
    } else {
        None
    };
    // Steering reaches the turn the person is watching. The queue is next
    // best, for agents and moments that can't be steered.
    if steer.is_some() {
        Offer {
            main: steer,
            other: queue,
            note,
        }
    } else {
        Offer {
            main: queue,
            other: None,
            note,
        }
    }
}

fn label(thread: &Thread, act: &Act) -> String {
    let mut title: String = thread.title.chars().take(40).collect();
    if title.len() < thread.title.len() {
        title.push('…');
    }
    match act {
        Act::Steer { .. } => format!("Steer “{title}”"),
        Act::Queue { .. } => format!("Add to the queue of “{title}”"),
        _ => format!("Reply in “{title}”"),
    }
}

fn reply(
    app: &App,
    k: &Kit,
    layer: &mut Vec<El>,
    thread: &Thread,
    place: Place,
    draft: &Draft,
) -> El {
    let project = thread.project_id.clone();
    let offer = offer(app, thread, draft);
    let known = (app.features.accounts).models(&thread.agent, thread.account_id.as_deref());
    let model = known.iter().find(|m| Some(&m.id) == thread.model.as_ref());
    let mut problem = parts::outdated(app)
        .or_else(|| send::problem(draft, Some(&thread.agent), model, project.as_deref()));
    let raised = access(app, thread, draft).filter(|access| *access != Access::None);
    let replying = matches!(offer.main, Some((_, Act::Reply { .. })));
    if problem.is_none() && replying && raised.is_some() && app.owns(thread) {
        problem = untrusted(app, thread);
    }
    let press = |act: &Act| -> Option<Press> {
        problem.is_none().then(|| {
            parts::plan(Plan {
                place: place.clone(),
                project: project.clone(),
                label: label(thread, act),
                act: act.clone(),
            })
        })
    };
    let main = offer.main.as_ref();
    let submit = main.and_then(|(_, act)| press(act));
    let mut actions = vec![];
    if let Some(stop) = stop(app, k, thread) {
        actions.push(stop);
    }
    if let Some((name, act)) = &offer.other
        && draft.sending.is_none()
    {
        let go = press(act);
        actions.push(ui::button(
            k,
            "composer-other",
            name,
            ButtonVariant::Ghost,
            go.is_some(),
            move |app, _| {
                if let Some(go) = &go {
                    // It goes away while the message is on its way.
                    app.pass("composer-other", "composer-text");
                    go(app);
                }
            },
        ));
    }
    let name = main.map_or("Send", |(name, _)| *name);
    actions.push(parts::primary(
        k,
        draft,
        name,
        ButtonVariant::Contrast,
        submit.clone(),
    ));
    let controls = if replying {
        access_control(app, k, layer, thread, &place, draft)
    } else {
        vec![]
    };
    let box_ = parts::editor(
        app,
        k,
        Editor {
            place,
            draft,
            label: "Message",
            placeholder: "Write a reply",
            rows: (2, 8),
            project: project.as_deref(),
            submit,
            controls,
            actions,
        },
    );
    let mut body = col().key("composer-reply").w_full().gap(6.0).child(box_);
    let words = offer.note.or(problem).filter(|words| !words.is_empty());
    if let Some(words) = words {
        body = body.child(caption(k, &words).key("composer-note").role("status"));
    }
    if replying && let Some(words) = access_change(app, thread, draft) {
        body = body.child(caption(k, &words).key("composer-access-note"));
    }
    body.child(footer(app, k, thread, main.map(|(name, _)| *name)))
}

fn caption(k: &Kit, words: &str) -> El {
    text(words.to_owned())
        .font(k.ty.small)
        .color(k.c.text_muted)
        .px(4.0)
        .w_full()
        .wrap_anywhere()
}

fn untrusted(app: &App, thread: &Thread) -> Option<String> {
    let project = app.project(thread.project_id.as_deref()?)?;
    (!project.trusted).then(|| {
        format!(
            "Trust {} in Settings before giving an agent access.",
            project.name
        )
    })
}

/// Say what a different access level does before it's sent.
fn access_change(app: &App, thread: &Thread, draft: &Draft) -> Option<String> {
    let next = access(app, thread, draft)?;
    let before = thread.access.known();
    thread.project_id.as_ref()?;
    let mut words = parts::access_detail(next).to_owned();
    if before.is_some_and(|before| before != next) {
        let before = before.map(parts::access_name).unwrap_or_default();
        words = format!(
            "{words} It had “{}” before, so the agent starts a fresh session.",
            before
        );
    }
    Some(words)
}

fn access_control(
    app: &App,
    k: &Kit,
    layer: &mut Vec<El>,
    thread: &Thread,
    place: &Place,
    draft: &Draft,
) -> Vec<El> {
    if thread.project_id.is_none() {
        return vec![];
    }
    if !parts::owner(app) {
        let name = thread
            .access
            .known()
            .map_or("Unknown access", parts::access_name);
        return vec![
            text(name)
                .font(k.ty.small_medium)
                .color(k.c.text_muted)
                .px(6.0)
                .shrink()
                .min_w(0.0)
                .truncate()
                .key("composer-access-fixed")
                .help("Only the owner can change this conversation’s access"),
        ];
    }
    let options = [Access::None, Access::Read, Access::Edit]
        .map(|access| SelectOption::new(parts::access_id(access), parts::access_name(access)));
    let place = place.clone();
    let pick = Pick {
        key: "composer-access",
        label: "Access",
        placeholder: "Access",
        options: options.into(),
        current: Some(parts::access_id(draft.access)),
        enabled: draft.sending.is_none(),
        inline: true,
    };
    vec![parts::pick(
        k,
        layer,
        pick,
        &app.features.composer.menus.access,
        |app| &mut app.features.composer.menus.access,
        move |app, id| {
            app.features.composer.drafts.at(&place).access = parts::access_from(id);
        },
    )]
}

/// Stop, for a turn on another device. A local turn's Stop is with the turn.
fn stop(app: &App, k: &Kit, thread: &Thread) -> Option<El> {
    let running = matches!(
        thread.status,
        Open::Known(Status::Running | Status::Waiting)
    );
    if app.owns(thread) || !running || !app.allows(REMOTE_TURN_CANCEL, None) {
        return None;
    }
    let stopping = app.features.composer.open.stopping.as_ref() == Some(&thread.turn_id);
    let (owner, id, turn) = (
        thread.owner_id.clone(),
        thread.thread_id.clone(),
        thread.turn_id.clone(),
    );
    Some(ui::button(
        k,
        "composer-stop",
        if stopping { "Stopping…" } else { "Stop" },
        ButtonVariant::Neutral,
        !stopping,
        move |app, _| send::stop(app, owner.clone(), id.clone(), turn.clone()),
    ))
}

/// The conversation's width when its panel and the sidebar have theirs.
fn room(app: &App) -> f32 {
    let mut room = app.window.get();
    if app.sidebar_pane.is_open() && !app.crowded() {
        room -= app.sidebar_pane.width();
    }
    if app.inspector.is_open() {
        room -= app.panel_width();
    }
    room
}

/// Who works where, and what Return does.
fn footer(app: &App, k: &Kit, thread: &Thread, action: Option<&str>) -> El {
    let mut facts = vec![];
    if let Some(id) = &thread.account_id {
        let account = app.shared.accounts.iter().find(|a| a.account_id == *id);
        if account.is_none() && accounts::known(app) != Some(true) {
            facts.push("Account details didn’t load".into());
        }
        facts.extend(account.map(|account| ui::visible(&account.name)));
        if account.is_some_and(parts::billed) {
            facts.push("Billed to its API key".into());
        }
    }
    let effort = thread.effort.as_ref().map(|effort| match effort {
        Open::Known(level) => level.as_str().to_owned(),
        Open::Unknown(name) => ui::visible(name),
    });
    facts.extend(match (thread.model.as_deref().map(ui::visible), effort) {
        (Some(model), Some(effort)) => Some(format!("{model}, {effort} effort")),
        (None, Some(effort)) => Some(format!("{effort} effort")),
        (model, None) => model,
    });
    if !app.owns(thread) {
        facts.push(parts::device_name(&thread.owner_id));
    }
    let project = thread.project_id.as_deref().and_then(|id| app.project(id));
    let folder = |path: &String| path.rsplit('/').next().map(ui::visible);
    match (project, &thread.path) {
        (Some(project), path) => {
            facts.push(ui::visible(&project.name));
            if path.is_some() && project.path.is_some() && *path != project.path {
                facts.push("Its own worktree".into());
            }
        }
        (None, Some(path)) => facts.extend(folder(path)),
        (None, None) => {}
    }
    // The keys matter least here, and the button beside them says the same.
    let hint = action.filter(|_| room(app) >= HINT_MIN).map(|action| {
        let does = match action {
            "Steer" => "Return steers",
            "Add to queue" => "Return adds to the queue",
            _ => "Return sends",
        };
        text(format!("{does}, Shift-Return adds a line"))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .key("composer-hint")
    });
    let fact = |words: String| {
        text(words)
            .font(k.ty.small)
            .color(k.c.text_muted)
            .truncate()
    };
    let who = fact(ui::visible(&parts::agent_name(&thread.agent)));
    let rest = facts.iter().map(|fact| format!("· {fact}"));
    let rest = rest.collect::<Vec<_>>().join(" ");
    row()
        .key("composer-footer")
        .w_full()
        .px(4.0)
        .gap(4.0)
        .child(who.max_w(180.0).key("composer-agent"))
        .child(
            fact(rest)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .key("composer-facts"),
        )
        .children(hint)
}
