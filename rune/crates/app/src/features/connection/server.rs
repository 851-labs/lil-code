//! Settings › Connection › Server: who this app talks to and what it may do.

use super::{
    connect::{self, Busy},
    parts::{self, mono, scope, state, title},
    problem::Doing,
    saved::Way,
};
use crate::{
    App, Hint,
    app::{Confirm, EMPTY, now_ms},
    ui,
};
use lil_rune_core::{
    Api, Failure, Gate, ServiceProblem,
    protocol::{
        Catalog, Grant,
        methods::{API_LIST, CLIENT_CURRENT},
    },
};
use rune::{El, col, row, text};
use rune_kit::{ButtonVariant, Callout, DescriptionList, Kit};
use std::sync::Arc;

/// What later checks of this server found.
#[derive(Default)]
pub struct Seen {
    /// Event streams opened so far. A new one means the server was away.
    streams: usize,
    check: Gate,
    checked: Option<Result<u64, Failure>>,
    grant: Option<Grant>,
    pub methods: Option<Catalog>,
}

#[cfg(test)]
impl Seen {
    pub fn checked(&self) -> bool {
        matches!(self.checked, Some(Ok(_)))
    }
}

/// The grant and methods as the server describes them now.
pub fn load(app: &mut App) {
    if app.allows(CLIENT_CURRENT, None) {
        app.load(CLIENT_CURRENT, EMPTY, None, |app, grant| {
            if let Ok(grant) = grant {
                app.features.connection.server.grant = Some(grant);
            }
        });
    }
    app.load(API_LIST, EMPTY, None, |app, methods| {
        if let Ok(methods) = methods {
            app.features.connection.server.methods = Some(methods);
        }
    });
}

/// After a gap in the stream, check that this is still the same server.
pub fn refreshed(app: &mut App) {
    let Some(api) = &app.api else { return };
    let calls = api.log();
    let streams = calls
        .iter()
        .filter(|call| call.method == "events" && call.failure.is_none())
        .count();
    let before = std::mem::replace(&mut app.features.connection.server.streams, streams);
    if before > 0 && streams > before {
        verify(app);
    }
}

pub fn verify(app: &mut App) {
    let Some(api) = app.api.clone() else { return };
    let Some(ticket) = app.features.connection.server.check.begin() else {
        return;
    };
    let same = api.clone();
    let work = async move { api.verify().await };
    app.link.run(work, move |app, result: Result<(), Failure>| {
        if !app.api.as_ref().is_some_and(|api| Arc::ptr_eq(api, &same)) {
            return;
        }
        let seen = &mut app.features.connection.server;
        let again = seen.check.finish(ticket) == Some(true);
        match result {
            Err(failure) if failure.revoked() => {
                app.revoke();
            }
            Err(failure @ Failure::Service(ServiceProblem::Changed)) => {
                // Nothing loaded from the other server can be trusted here.
                let way = app.features.connection.saved.way.unwrap_or(Way::Address);
                app.disconnect();
                app.features.hide();
                let setup = &mut app.features.connection.setup;
                setup.page = way.into();
                setup.problem = Some((failure, Doing::Connecting(way)));
            }
            Err(failure) => seen.checked = Some(Err(failure)),
            Ok(()) => {
                seen.checked = Some(Ok(now_ms()));
                load(app);
                if again {
                    verify(app);
                }
            }
        }
    });
}

pub fn view(app: &App, api: &Arc<Api>, k: &Kit) -> El {
    col()
        .key("server")
        .w_full()
        .gap(16.0)
        .children(parts::problem(app, k))
        .child(identity(app, api, k).key("identity"))
        .child(access(app, api, k))
}

fn identity(app: &App, api: &Arc<Api>, k: &Kit) -> El {
    let seen = &app.features.connection.server;
    let busy = app.features.connection.setup.busy;
    let managed = api.endpoint().is_some();
    let hello = &api.hello;
    let mut capabilities = hello.capabilities.clone();
    capabilities.sort();
    let capabilities = if capabilities.is_empty() {
        "None reported".into()
    } else {
        capabilities.join(", ")
    };
    let mut facts = DescriptionList::new()
        .key("server-facts")
        .label("Server")
        .item(
            "Run by",
            match (managed, connect::may_stop(app)) {
                (false, _) => "Something outside this app",
                (true, true) => "This app",
                (true, false) => "This app’s profile, started elsewhere",
            },
        )
        .item_el("Address", mono(k, api.url()))
        .item_el("Device ID", mono(k, api.device_id()))
        .item("API version", hello.version.to_string())
        .item("Capabilities", capabilities)
        .item(
            "Largest request",
            format!("{} KB", hello.max_request_bytes / 1024),
        );
    if let Some(endpoint) = api.endpoint() {
        facts = facts.item_el("Current run", mono(k, &endpoint.instance_id));
    }

    let (color, words) = match (&app.stream_failure, app.live) {
        (_, true) => (k.c.success.fg, "Live. Changes appear as they happen."),
        (Some(Failure::Rejected { status: 403, .. }), _) => (
            k.c.warning.fg,
            "Not live. This token can’t follow changes, so refresh to see them.",
        ),
        (Some(_), _) if parts::stuck(app, k).is_some() => (
            k.c.warning.fg,
            "Not connected. What you see may be out of date.",
        ),
        (Some(_), _) => (
            k.c.warning.fg,
            "Reconnecting. What you see may be out of date.",
        ),
        (None, _) => (k.c.text_muted, "Connecting to live updates"),
    };
    let mut live = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(state(k, color, words).grow(1.0).shrink().min_w(0.0));
    if !app.live {
        live = live.child(ui::button(
            k,
            "refresh-now",
            "Refresh now",
            ButtonVariant::Neutral,
            true,
            |app, _| app.refresh(&Hint::Everything),
        ));
    }

    let checking = seen.check.busy();
    let checked = match &seen.checked {
        _ if checking => Some(ui::note(k, "Checking the server…")),
        None => None,
        Some(Ok(at)) => Some(
            ui::note(
                k,
                &match ui::ago(*at, now_ms()).as_str() {
                    "now" => "Verified just now. It’s the same server.".to_owned(),
                    ago => format!("Verified {ago} ago. It’s the same server."),
                },
            )
            .role("status"),
        ),
        Some(Err(failure)) => Some(ui::failure(k, failure)),
    };

    let idle = busy.is_none();
    let known = app.features.connection.saved.way.is_some();
    let mut actions = row()
        .key("server-actions")
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .child(ui::button(
            k,
            "verify",
            "Verify again",
            ButtonVariant::Neutral,
            idle && !checking,
            |app, _| verify(app),
        ))
        .child(ui::button(
            k,
            "reconnect",
            if busy == Some(Busy::Connecting) {
                "Reconnecting…"
            } else {
                "Reconnect…"
            },
            ButtonVariant::Neutral,
            idle && known,
            |app, _| ask_reconnect(app),
        ))
        .child(ui::button(
            k,
            "disconnect",
            "Disconnect…",
            ButtonVariant::Neutral,
            idle,
            |app, _| ask_disconnect(app),
        ));
    if busy == Some(Busy::Connecting) {
        actions = actions.child(ui::button(
            k,
            "cancel-reconnect",
            "Cancel",
            ButtonVariant::Ghost,
            true,
            |app, _| {
                app.focus = Some("reconnect".into());
                connect::cancel(app);
            },
        ));
    }
    if managed {
        actions = actions.child(ui::button(
            k,
            "stop-server",
            if busy == Some(Busy::Stopping) {
                "Stopping…"
            } else {
                "Stop server…"
            },
            ButtonVariant::Danger,
            idle && connect::may_stop(app),
            |app, _| ask_stop(app),
        ));
    }

    let mut card = ui::card(k)
        .child(title(k, "Server"))
        .child(live)
        .child(facts.build(k))
        .children(checked.map(|checked| checked.key("checked")))
        .child(actions);
    if managed && !connect::may_stop(app) {
        card = card.child(ui::note(
            k,
            "This app didn’t start the server, so it can’t stop it.",
        ));
    } else if managed {
        card = card.child(ui::note(
            k,
            "Agent programs and network options are set when the server starts. To change them, stop the server first.",
        ));
    }
    card
}

fn access(app: &App, api: &Arc<Api>, k: &Kit) -> El {
    let grant = app
        .features
        .connection
        .server
        .grant
        .as_ref()
        .or(api.grant.as_ref());
    let managed = api.endpoint().is_some();
    let mut card = ui::card(k).key("access").child(title(k, "Access"));
    let Some(grant) = grant else {
        return card.child(
            Callout::warning().wrap_anywhere()
                .title("The server can’t report this token’s access")
                .description(
                    "Actions stay off because the app can’t confirm they’re allowed. Update the server to use them.",
                )
                .build(k),
        );
    };
    let mut scopes = grant.scopes.clone();
    scopes.sort();
    let mut list = col()
        .w_full()
        .gap(8.0)
        .role("list")
        .label("Permissions".to_owned());
    for name in &scopes {
        let (label, detail) = scope(name);
        list = list.child(
            row()
                .w_full()
                .gap(12.0)
                .role("listitem")
                .label(format!("{label}: {detail}"))
                .child(
                    text(label.to_owned())
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .w(112.0)
                        .wrap_anywhere(),
                )
                .child(
                    text(detail)
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap_anywhere(),
                ),
        );
    }
    let facts = DescriptionList::new()
        .key("access-facts")
        .label("Access")
        .item_el("Client ID", mono(k, &grant.client_id))
        .item("Limits", limits(app, grant));
    card = card.child(facts.build(k)).child(list);
    if managed {
        card = card
            .child(ui::note(
                k,
                "This is the token the app reads with. Project tools use a separate token for each project. Turns, approvals and settings go through the server’s private owner channel on this computer.",
            ))
            .child(row().key("renew-row").child(ui::button(
                k,
                "renew",
                "Renew access…",
                ButtonVariant::Neutral,
                app.features.connection.setup.busy.is_none(),
                |app, _| parts::ask_renew(app),
            )));
    }
    card
}

/// What a grant is restricted to, by name when this app knows it.
fn limits(app: &App, grant: &Grant) -> String {
    let project = grant.project_id.as_ref().map(|id| {
        let known = app.project(id).map(|project| project.name.clone());
        known.unwrap_or_else(|| id.clone())
    });
    let account = grant.account_id.as_ref().map(|id| {
        let known = app.shared.accounts.iter().find(|a| a.account_id == *id);
        known.map_or_else(|| id.clone(), |account| ui::visible(&account.name))
    });
    match (project, account) {
        (None, None) => "None. It covers every project and account.".into(),
        (Some(project), None) => format!("Only the project “{project}”"),
        (None, Some(account)) => {
            format!("Only conversations for “{account}” without a project")
        }
        (Some(project), Some(account)) => {
            format!("Only conversations for “{account}” in “{project}”")
        }
    }
}

fn ask_reconnect(app: &mut App) {
    app.ask(Confirm {
        title: "Reconnect now?".into(),
        body: "The app reloads everything from the server. What you’ve typed is kept. Work on the server isn’t affected.".into(),
        action: "Reconnect".into(),
        danger: false,
        run: Box::new(connect::reconnect),
    });
}

fn ask_disconnect(app: &mut App) {
    app.ask(Confirm {
        title: "Disconnect from this server?".into(),
        body: "The server keeps running and so does its work. What you’ve typed is kept for when you connect to this server again. The app won’t reconnect until you ask.".into(),
        action: "Disconnect".into(),
        danger: false,
        run: Box::new(connect::leave),
    });
}

fn ask_stop(app: &mut App) {
    app.ask(Confirm {
        title: "Stop the server?".into(),
        body: "Scheduled tasks won’t run and paired devices can’t reach this computer until you start it again. A busy server refuses to stop. Your data stays.".into(),
        action: "Stop server".into(),
        danger: true,
        run: Box::new(connect::stop),
    });
}
