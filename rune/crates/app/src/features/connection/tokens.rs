//! Tokens for other clients: issue a narrow one, show it once, revoke it.

use super::{
    connect,
    parts::{self, scope, title},
    saved::Client,
    server,
};
use crate::ui::{Marked as _, Off as _, Says as _};
use crate::{
    App,
    app::{Confirm, Outcome, Unresolved, now_ms},
    ui,
};
use lil_rune_core::{
    Api, Failure, Prepared, fresh_id,
    protocol::{
        Ack, Issue, Issued, Revoke, Scope,
        methods::{CLIENT_ISSUE, CLIENT_REVOKE},
    },
};
use rune::{El, SecretInput, TextEdit, col, row, text};
use rune_kit::{
    ButtonVariant, Callout, Checkbox, DescriptionList, Dialog, Kit, Select, SelectAppearance,
    SelectOption, SelectState, TextInput,
};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

const SCOPES: [Scope; 10] = [
    Scope::Read,
    Scope::Organize,
    Scope::Run,
    Scope::Approve,
    Scope::FileRead,
    Scope::FileWrite,
    Scope::Git,
    Scope::Mcp,
    Scope::Extension,
    Scope::Terminal,
];

/// How long a copied token stays on the clipboard.
const CLIPBOARD: Duration = Duration::from_secs(90);

/// A new token while its one-time dialog is open.
struct Shown {
    request: String,
    client_id: String,
    token: SecretInput,
    copied: bool,
    /// Its answer came late, so it isn't the one asked for last.
    late: bool,
}

#[derive(Default)]
pub struct Tokens {
    chosen: [bool; SCOPES.len()],
    project: Option<String>,
    account: Option<String>,
    projects_open: SelectState,
    accounts_open: SelectState,
    host_shell: bool,
    issuing: bool,
    issue_failure: Option<Failure>,
    shown: Option<Shown>,
    client: TextEdit,
    revoking: bool,
    revoke_failure: Option<Failure>,
}

#[cfg(test)]
impl Tokens {
    pub fn shown_client(&self) -> Option<String> {
        self.shown.as_ref().map(|shown| shown.client_id.clone())
    }

    pub fn revoke_failed(&self) -> bool {
        self.revoke_failure.is_some()
    }
}

fn tokens(app: &mut App) -> &mut Tokens {
    &mut app.features.connection.tokens
}

impl Tokens {
    pub fn settled(&mut self) {
        crate::features::clear(&mut self.issue_failure);
        crate::features::clear(&mut self.revoke_failure);
    }

    /// Keep the form, but not the consent or anything the server answered.
    pub fn forget(&mut self) {
        *self = Self {
            chosen: self.chosen,
            project: self.project.take(),
            account: self.account.take(),
            client: std::mem::take(&mut self.client),
            ..Self::default()
        };
    }

    #[cfg(test)]
    pub fn chose(&self) -> bool {
        self.chosen.contains(&true)
    }

    fn scopes(&self) -> Vec<Scope> {
        SCOPES
            .into_iter()
            .zip(self.chosen)
            .filter_map(|(scope, on)| on.then_some(scope))
            .collect()
    }

    /// The request whose token is on screen.
    pub fn shown(&self) -> Option<&String> {
        self.shown.as_ref().map(|shown| &shown.request)
    }

    /// The one on screen may not have been copied yet.
    pub fn can_show(&self) -> bool {
        self.shown.is_none()
    }

    /// The first rule this request breaks, in words. The server checks too.
    fn missing(&self, trusted: Option<bool>) -> Option<&'static str> {
        let scopes = self.scopes();
        let has = |scope| scopes.contains(&scope);
        let files = [
            Scope::FileRead,
            Scope::FileWrite,
            Scope::Git,
            Scope::Mcp,
            Scope::Extension,
            Scope::Terminal,
        ];
        let checkout = files.into_iter().any(has);
        if scopes.is_empty() {
            Some("Choose at least one permission.")
        } else if has(Scope::Organize) && !has(Scope::Read) {
            Some("Organize also needs Read.")
        } else if has(Scope::FileWrite) && !has(Scope::FileRead) {
            Some("Edit files also needs Read files, or the client can’t open them.")
        } else if has(Scope::Approve) && !has(Scope::Read) {
            Some("Approve also needs Read, so the client can see what it’s allowing.")
        } else if checkout && self.project.is_none() {
            Some("Choose one project for file, Git, tool and terminal access.")
        } else if checkout && trusted == Some(false) {
            Some(
                "This project isn’t trusted on this computer. Trust it in Settings › Projects first.",
            )
        } else if self.account.is_some()
            && !has(Scope::Run)
            && scopes
                .iter()
                .any(|scope| !matches!(scope, Scope::Read | Scope::Organize))
        {
            Some("With one account, choose only Read and Organize, or include Run.")
        } else if has(Scope::Terminal) && !self.host_shell {
            Some("Confirm that this client may run any command as you.")
        } else {
            None
        }
    }
}

fn trusted(app: &App) -> Option<bool> {
    let id = app.features.connection.tokens.project.as_ref()?;
    app.project(id).map(|project| project.trusted)
}

fn issue(app: &mut App) {
    let trusted = trusted(app);
    let state = tokens(app);
    if state.issuing || state.missing(trusted).is_some() {
        return;
    }
    let scopes = state.scopes();
    let input = Issue {
        request_id: fresh_id(),
        allow_host_shell: scopes.contains(&Scope::Terminal),
        scopes: scopes.clone(),
        project_id: state.project.clone(),
        account_id: state.account.clone(),
    };
    state.issuing = true;
    state.issue_failure = None;
    let id = input.request_id.clone();
    app.send(
        CLIENT_ISSUE,
        input,
        None,
        "Issue a client token",
        move |app, result| {
            let scopes = scopes.iter().map(|s| s.as_str().into()).collect();
            issued(app, &id, scopes, result)
        },
    );
}

fn issued(app: &mut App, id: &str, scopes: Vec<String>, result: Outcome<Issued>) {
    let state = tokens(app);
    state.issuing = false;
    match result {
        Ok(made) => {
            state.chosen = Default::default();
            state.host_shell = false;
            state.issue_failure = None;
            list(app, made.client_id.clone(), scopes);
            // Otherwise the app lists it until someone asks to see it.
            if super::shows_tokens(app) {
                show(app, id, made, false);
            }
        }
        Err(failure) => state.issue_failure = Some(failure),
    }
}

fn show(app: &mut App, id: &str, made: Issued, late: bool) {
    tokens(app).shown = Some(Shown {
        request: id.to_owned(),
        client_id: made.client_id,
        token: SecretInput::new(made.token),
        copied: false,
        late,
    });
}

/// An issue whose reply was lost. The server may have made the token.
fn lost(app: &App) -> Option<&Unresolved> {
    let mut all = app.unresolved.iter();
    let shown = app.features.connection.tokens.shown();
    all.find(|entry| {
        entry.item.method == CLIENT_ISSUE.name() && shown != Some(&entry.item.request_id)
    })
}

/// Client IDs are short. A pasted token must never reach a label or a file.
fn looks_like_token(id: &str) -> bool {
    id.len() > 40 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn ask_revoke(app: &mut App, id: String) {
    let state = tokens(app);
    state.revoke_failure = None;
    if looks_like_token(&id) {
        state.client.clear();
        state.revoke_failure = Some(Failure::Invalid(
            "That isn’t a client ID, so it was cleared. Enter the ID shown beside the token when it was issued."
                .into(),
        ));
        return;
    }
    let current = app.api.as_ref().and_then(|api| api.grant.as_ref());
    let own = current.is_some_and(|grant| grant.client_id == id);
    let (title, body) = if own {
        (
            "Revoke the access you’re using?",
            "This app is using this token right now. It will disconnect and clear what it loaded, and you’ll need new access to come back. Work that’s running continues.".to_owned(),
        )
    } else {
        (
            "Revoke this client?",
            format!(
                "Client {id} stops working at once and its terminals close. Work it started continues. This can’t be undone."
            ),
        )
    };
    app.ask(Confirm {
        title: title.into(),
        body,
        action: "Revoke".into(),
        danger: true,
        run: Box::new(move |app| revoke(app, id)),
    });
}

/// A client that no longer has access isn't listed or named in the form.
fn forget(app: &mut App, id: &str) {
    let clients = &mut app.features.connection.saved.clients;
    let before = clients.len();
    clients.retain(|client| client.client_id != id);
    if clients.len() != before {
        connect::save(app);
    }
    let state = tokens(app);
    if state.client.text.trim() == id {
        state.client.clear();
    }
}

/// Remember a new client, so it can be revoked. The server lists none.
fn list(app: &mut App, client_id: String, scopes: Vec<String>) {
    let Some(device_id) = app.api.as_ref().map(|api| api.device_id().to_owned()) else {
        return;
    };
    let clients = &mut app.features.connection.saved.clients;
    if clients.iter().all(|client| client.client_id != client_id) {
        clients.push(Client {
            device_id,
            client_id,
            scopes,
            issued_at: now_ms(),
        });
        connect::save(app);
    }
}

/// Show a token from an earlier request, unless it has ended since. Until
/// it's on screen the request stays saved, so the token can be fetched again.
fn recover(app: &mut App, item: &Prepared, scopes: Vec<String>, made: Issued) {
    // Whatever happens next, someone can revoke it.
    list(app, made.client_id.clone(), scopes);
    app.hold(item);
    let Some(api) = app.api.clone().filter(|_| super::shows_tokens(app)) else {
        return;
    };
    let (id, epoch) = (item.request_id.clone(), app.epoch);
    tokens(app).issuing = true;
    let mut entries = app.unresolved.iter_mut();
    if let Some(entry) = entries.find(|entry| entry.item.request_id == id) {
        entry.retrying = true;
    }
    let work = async move {
        // Never send a token to whatever took over the server's port.
        api.verify().await?;
        let ended = lil_rune_core::refuses(api.url(), &made.token).await;
        Ok((made, ended))
    };
    app.link
        .run(work, move |app, result: Outcome<(Issued, bool)>| {
            if app.epoch != epoch {
                return;
            }
            tokens(app).issuing = false;
            let mut entries = app.unresolved.iter_mut();
            if let Some(entry) = entries.find(|entry| entry.item.request_id == id) {
                entry.retrying = false;
                entry.failure = result.as_ref().err().cloned();
            }
            match result {
                Ok((made, true)) => {
                    app.seen(&id);
                    forget(app, &made.client_id);
                    tokens(app).issue_failure = Some(Failure::Invalid(
                        "The token from the last request doesn’t work any more. Issue a new one."
                            .into(),
                    ));
                }
                Ok((made, false)) if super::shows_tokens(app) => {
                    tokens(app).issue_failure = None;
                    show(app, &id, made, true);
                }
                Ok(_) | Err(_) => {}
            }
        });
}

/// The server did this after all. Its first answer was lost.
pub(super) fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    if item.method == CLIENT_ISSUE.name() {
        let input = serde_json::from_str::<Issue>(item.body());
        let scopes = input.map(|input| input.scopes).unwrap_or_default();
        let scopes = scopes.iter().map(|s| s.as_str().into()).collect();
        return match Issued::deserialize(value) {
            Ok(made) => recover(app, item, scopes, made),
            Err(_) => issued(app, &item.request_id, scopes, Err(Failure::Unreadable)),
        };
    }
    if item.method != CLIENT_REVOKE.name() {
        return;
    }
    let input = item.value().unwrap_or_default();
    if let Some(id) = input["clientId"].as_str() {
        forget(app, id);
        tokens(app).revoke_failure = None;
    }
}

fn revoke(app: &mut App, id: String) {
    let state = tokens(app);
    if std::mem::replace(&mut state.revoking, true) {
        return;
    }
    let input = Revoke {
        request_id: fresh_id(),
        client_id: id.clone(),
    };
    app.send(
        CLIENT_REVOKE,
        input,
        None,
        format!("Revoke client {id}"),
        move |app, result: Outcome<Ack>| {
            tokens(app).revoking = false;
            // An ID the server doesn’t know has nothing left to revoke.
            let gone = result.is_ok() || result.as_ref().is_err_and(|f| f.is("not_found"));
            if gone {
                forget(app, &id);
            }
            match result {
                Ok(_) => {
                    app.notify("Client revoked");
                    // Its row, and the button that was pressed, go away.
                    app.follow = Some(("client-id".into(), &["revoke"]));
                    server::load(app);
                }
                Err(failure) => {
                    tokens(app).revoke_failure = Some(failure);
                    app.reveal = Some("revoke-failure".into());
                }
            }
        },
    );
}

pub fn view(app: &App, api: &Api, k: &Kit, layer: &mut Vec<El>) -> El {
    col()
        .key("tokens")
        .w_full()
        .gap(16.0)
        .child(issue_card(app, k, layer))
        .child(revoke_card(app, api, k))
}

fn issue_card(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.connection.tokens;
    let allowed = app.allows(CLIENT_ISSUE, None);
    let mut card = ui::card(k)
        .key("issue")
        .child(title(k, "New client token"))
        .child(ui::note(
            k,
            "Give another app only the access it needs. A token works on this computer until you revoke it. One that can use files, Git, tools or terminals also ends when its project’s folder or trust changes. This server has no expiring tokens.",
        ));
    if !allowed {
        return card.child(
            Callout::neutral()
                .wrap_anywhere()
                .title("Only the owner can issue tokens")
                .description("Connect with the owner token, or use this Mac’s own server.")
                .build(k),
        );
    }

    let mut scopes = col()
        .w_full()
        .gap(10.0)
        .role("group")
        .label("Permissions".to_owned());
    for (index, item) in SCOPES.into_iter().enumerate() {
        let (label, detail) = scope(item.as_str());
        scopes = scopes.child(parts::check(
            k,
            &format!("scope-{}", item.as_str()),
            state.chosen[index],
            label,
            detail,
            move |app| {
                let state = tokens(app);
                state.chosen[index] = !state.chosen[index];
                if item == Scope::Terminal {
                    // Consent belongs to this one choice.
                    state.host_shell = false;
                }
            },
        ));
    }
    card = card.child(scopes);

    if state.scopes().contains(&Scope::Terminal) {
        card = card.child(
            Callout::warning().wrap_anywhere()
                .title("Terminal access isn’t limited to the project")
                .description("The client can run any command with your account, read your files and use your network.")
                .child(
                    Checkbox::new(state.host_shell)
                        .label("Let this client run any command as me")
                        .wrap()
                        .on_toggle(|app: &mut App| {
                            let state = tokens(app);
                            state.host_shell = !state.host_shell;
                        })
                        .build(k)
                        .key("host-shell"),
                )
                .build(k)
                .key("host-shell-warning"),
        );
    }

    let mut projects = vec![SelectOption::new("", "Every project")];
    projects.extend(app.shared.projects.iter().map(|project| {
        let option = SelectOption::new(project.project_id.clone(), ui::visible(&project.name));
        if project.trusted {
            option
        } else {
            option.detail("Not trusted")
        }
    }));
    let mut accounts = vec![SelectOption::new("", "Every account")];
    accounts.extend(app.shared.accounts.iter().map(|account| {
        SelectOption::new(account.account_id.clone(), ui::visible(&account.name))
            .detail(ui::visible(&account.agent))
    }));
    let project = Select::options("token-project", projects)
        .marked(k)
        .label("Project")
        .appearance(SelectAppearance::Field)
        .fill()
        .current(Some(state.project.as_deref().unwrap_or_default()))
        .open_state(&state.projects_open, |app: &mut App| {
            &mut tokens(app).projects_open
        })
        .on_choose(|app: &mut App, id: &str, _: &mut rune::Tx| {
            tokens(app).project = (!id.is_empty()).then(|| id.to_owned());
        })
        .build(k, layer);
    let account = Select::options("token-account", accounts)
        .marked(k)
        .label("Account")
        .appearance(SelectAppearance::Field)
        .fill()
        .current(Some(state.account.as_deref().unwrap_or_default()))
        .open_state(&state.accounts_open, |app: &mut App| {
            &mut tokens(app).accounts_open
        })
        .on_choose(|app: &mut App, id: &str, _: &mut rune::Tx| {
            tokens(app).account = (!id.is_empty()).then(|| id.to_owned());
        })
        .build(k, layer);
    let half = |el: El| el.grow(1.0).shrink().min_w(0.0);
    card = card
        .child(
            row()
                .key("token-limits")
                .w_full()
                .gap(12.0)
                .child(half(ui::field(k, "Project", project)))
                .child(half(ui::field(k, "Account", account))),
        )
        .child(
            ui::note(
                k,
                if state.account.is_some() && state.project.is_none() {
                    "The client sees only this account’s conversations without a project."
                } else {
                    "Limits which conversations the client can see."
                },
            )
            .key("limits-note"),
        );

    if let Some(entry) = lost(app) {
        let id = entry.item.request_id.clone();
        let moved = app.moved(&entry.item);
        card = card.child(
            Callout::warning().wrap_anywhere()
                .title(if entry.item.confirmed {
                    "A token is waiting"
                } else {
                    "A token may already exist"
                })
                .description(if moved {
                    "The project’s folder changed since the last request, so it can’t be repeated, and a token made for the old folder no longer works. Issue a new one."
                } else {
                    "The app never showed the answer to the last request. Getting it doesn’t make another one."
                })
                .child(row().children((!moved).then(|| {
                    ui::button(
                        k,
                        "recover-token",
                        "Get that token",
                        ButtonVariant::Neutral,
                        !entry.retrying && !state.issuing,
                        move |app, _| app.retry(&id),
                    )
                })))
                .build(k)
                .key("lost-token"),
        );
    }
    if let Some(failure) = &state.issue_failure {
        card = card.child(ui::failure(k, failure).key("issue-failure"));
    }
    let missing = state.missing(trusted(app));
    let issuing = state.issuing || lost(app).is_some_and(|entry| entry.retrying);
    card.child(
        row()
            .key("issue-actions")
            .w_full()
            .gap(12.0)
            .center_y()
            .child(ui::button(
                k,
                "issue-token",
                if issuing { "Issuing…" } else { "Issue token" },
                ButtonVariant::Contrast,
                missing.is_none() && !issuing,
                |app, _| issue(app),
            ))
            .children(missing.map(|words| {
                ui::note(k, words)
                    .key("issue-missing")
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
            })),
    )
}

fn revoke_card(app: &App, api: &Api, k: &Kit) -> El {
    let state = &app.features.connection.tokens;
    let allowed = app.allows(CLIENT_REVOKE, None);
    let own = api.grant.as_ref().map(|grant| grant.client_id.as_str());
    let mut card = ui::card(k).key("revoke").child(title(k, "Revoke a client"));
    if !allowed {
        return card.child(ui::note(k, "Only the owner can revoke clients."));
    }
    card = card.child(ui::note(
        k,
        "The server doesn’t list its clients. The ones issued here are kept below. Enter the client ID for any other.",
    ));
    let clients = app.features.connection.saved.clients.iter();
    let mut any = false;
    let mut list = col()
        .w_full()
        .gap(8.0)
        .role("list")
        .label("Clients issued here".to_owned());
    for client in clients.filter(|client| client.device_id == api.device_id()) {
        any = true;
        let id = client.client_id.clone();
        let names: Vec<_> = client.scopes.iter().map(|name| scope(name).0).collect();
        let age = match ui::ago(client.issued_at, now_ms()).as_str() {
            "now" => "issued just now".to_owned(),
            ago => format!("issued {ago} ago"),
        };
        list = list.child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .role("listitem")
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(id.clone())
                                .font(k.ty.mono)
                                .color(k.c.text_base)
                                .w_full()
                                .truncate()
                                .selectable(true),
                        )
                        .child(ui::note(k, &format!("{}, {age}", names.join(", ")))),
                )
                .child(
                    rune_kit::Button::new("Revoke…")
                        .off(k, ButtonVariant::Danger, state.revoking)
                        .on_press({
                            let id = id.clone();
                            move |app: &mut App| ask_revoke(app, id.clone())
                        })
                        .build(k)
                        .label(format!("Revoke client {id}"))
                        .key(format!("revoke-{id}")),
                ),
        );
    }
    if any {
        card = card.child(list);
    }
    let typed = state.client.text.trim();
    let mut input = parts::input(
        k,
        "client-id",
        "Client ID",
        "The ID shown when the token was issued",
        &state.client,
        |app| &mut tokens(app).client,
    );
    if state
        .revoke_failure
        .as_ref()
        .is_some_and(|f| f.is("not_found"))
    {
        input = input.append_control_description("No client has this ID");
    }
    card = card.child(ui::field(
        k,
        "Client ID",
        row()
            .w_full()
            .gap(8.0)
            .child(input.grow(1.0).shrink().min_w(0.0))
            .child(ui::button(
                k,
                "revoke-client",
                if state.revoking {
                    "Revoking…"
                } else {
                    "Revoke client…"
                },
                ButtonVariant::Danger,
                !typed.is_empty() && !state.revoking,
                |app, _| {
                    let id = tokens(app).client.text.trim().to_owned();
                    ask_revoke(app, id);
                },
            )),
    ));
    if own.is_some_and(|own| own == typed) {
        card = card.child(
            Callout::warning()
                .wrap_anywhere()
                .title("This is the access you’re using")
                .description("Revoking it disconnects this app.")
                .build(k)
                .key("own-client"),
        );
    }
    if let Some(failure) = &state.revoke_failure {
        card = card.child(if failure.is("not_found") {
            Callout::neutral().wrap_anywhere()
.says("No client has this ID", "Check it against the ID shown when the token was issued. The owner’s own token can’t be revoked. It changes when the server restarts.")
                .build(k)
                .key("revoke-failure")
                .role("alert")
        } else {
            ui::failure(k, failure).key("revoke-failure")
        });
    }
    card
}

/// The one time a new token can be seen.
pub fn reveal(app: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some(shown) = &app.features.connection.tokens.shown else {
        return;
    };
    let close = |app: &mut App| {
        // One that nobody copied or looked at can still be fetched.
        if let Some(shown) = tokens(app).shown.take() {
            let mut held = app.unresolved.iter();
            let held = held.any(|entry| entry.item.request_id == shown.request);
            let next = if held { "recover-token" } else { "issue-token" };
            app.focus = Some(next.into());
        }
    };
    let visible = shown.token.is_revealed();
    // A secure field keeps the value out of the accessibility tree and undo.
    let field = TextInput::new(shown.token.as_secure_edit())
        .secure()
        .revealed(visible)
        .read_only(true)
        .label("New token")
        .description("Hidden. Use Copy token.")
        .width(None)
        .text_style(k.ty.mono)
        .on_edit_opt(|app: &mut App| {
            let shown = tokens(app).shown.as_mut();
            shown.map(|shown| shown.token.as_secure_edit_mut())
        })
        .build(k)
        .key("new-token");
    let facts = DescriptionList::new()
        .key("new-client")
        .label("Client")
        .item_el("Client ID", parts::mono(k, &shown.client_id));
    let body = col()
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(field.grow(1.0).shrink().min_w(0.0))
                .child(ui::button(
                    k,
                    "show-token",
                    if visible { "Hide" } else { "Show" },
                    ButtonVariant::Neutral,
                    true,
                    |app, _| {
                        if let Some(shown) = &mut tokens(app).shown {
                            shown.token.toggle_visibility();
                            let request = shown.request.clone();
                            app.seen(&request);
                        }
                    },
                )),
        )
        .child(facts.build(k))
        .child(ui::note(
            k,
            "Paste it into the other app’s private settings. Keep it out of commands, logs and shared files. The copy is cleared from the clipboard after 90 seconds.",
        ));
    let footer = row()
        .key("dismiss-token-row")
        .gap(8.0)
        .child(ui::button(
            k,
            "dismiss-token",
            "Done",
            ButtonVariant::Ghost,
            true,
            move |app, _| close(app),
        ))
        .child(ui::button(
            k,
            "copy-token",
            if shown.copied { "Copied" } else { "Copy token" },
            ButtonVariant::Contrast,
            true,
            |app, tx| {
                if let Some(shown) = &mut tokens(app).shown {
                    shown
                        .token
                        .expose_secret(|token| drop(tx.copy_secret(token, CLIPBOARD)));
                    shown.copied = true;
                    let request = shown.request.clone();
                    app.say.push("Copied.".into());
                    app.seen(&request);
                }
            },
        ));
    Dialog::new(format!("token-{}", shown.client_id), "Copy this token now")
        .open(true)
        .description(if shown.late {
            "This is from an earlier request. It’s shown only once. Anyone who has it can use this access."
        } else {
            "It’s shown only once. Anyone who has it can use this access."
        })
        .child(body)
        .footer(footer)
        .width(480.0)
        .fit()
        .click_outside(false)
        .close_button(false)
        .body_padded(true)
        .on_close(close)
        .build(k, layer);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(scopes: &[Scope]) -> Tokens {
        let mut state = Tokens::default();
        for (on, scope) in state.chosen.iter_mut().zip(SCOPES) {
            *on = scopes.contains(&scope);
        }
        state
    }

    #[test]
    fn each_rule_is_explained_before_sending() {
        let says = |state: &Tokens, trusted, words: &str| {
            assert!(state.missing(trusted).unwrap().contains(words), "{words}");
        };
        says(&with(&[]), None, "at least one");
        says(&with(&[Scope::Organize]), None, "needs Read");
        says(&with(&[Scope::FileWrite]), None, "Read files");
        says(&with(&[Scope::Approve]), None, "needs Read");
        says(&with(&[Scope::Git]), None, "Choose one project");
        assert_eq!(with(&[Scope::Read, Scope::Run]).missing(None), None);

        let mut state = with(&[Scope::Read, Scope::Terminal]);
        state.project = Some("p".into());
        says(&state, Some(false), "isn’t trusted");
        says(&state, Some(true), "any command as you");
        state.host_shell = true;
        assert_eq!(state.missing(Some(true)), None);
        state.account = Some("a".into());
        says(&state, Some(true), "include Run");
    }

    #[test]
    fn a_pasted_token_is_not_taken_for_a_client_id() {
        assert!(!looks_like_token("5f0c7f0e-0f6e-4b39-9d3c-3a5b1f0b7a11"));
        assert!(looks_like_token(&"a".repeat(43)) && looks_like_token("a_b"));
    }
}
