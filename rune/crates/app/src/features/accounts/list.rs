//! Settings › Accounts.

use super::{Entry, agent_name, agents, form, login, method_name, settled};
use crate::features::connection;
use crate::{
    App,
    app::{Confirm, Hint},
    ui,
};
use lil_rune_core::{
    fresh_id,
    model::Open,
    protocol::{
        AccountAuth, BindAccount, CredentialStatus, RemoveAccount,
        methods::{ACCOUNT_BIND, ACCOUNT_REMOVE, ACCOUNT_SAVE},
    },
};
use rune::{El, col, row, text};
use rune_kit::{Badge, BadgeVariant, ButtonVariant, Kit};

pub(super) fn view(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.accounts;
    let mut page = col().key("accounts").w_full().gap(16.0);
    if super::sees_accounts(app) {
        page = page.child(
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .child(
                    ui::heading(
                        k,
                        "Accounts",
                        "Shared with your paired computers. Each computer signs in to subscriptions on its own.",
                    )
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
                )
                .child(ui::button(
                    k,
                    "add-account",
                    "Add account",
                    ButtonVariant::Contrast,
                    form::can_add(app),
                    |app, _| form::add(app),
                )).key("head"),
        );
        let known =
            |failure: &&lil_rune_core::Failure| state.accounts.loaded && app.bannered(failure);
        if let Some(failure) = state.accounts.failure.as_ref().filter(|f| !known(f)) {
            page =
                page.child(ui::failure(k, failure))
                    .child(row().key("accounts-retry-row").child(ui::button(
                        k,
                        "accounts-retry",
                        "Try again",
                        ButtonVariant::Neutral,
                        true,
                        |app, _| {
                            app.pass("accounts-retry", "settings-tab-Accounts");
                            super::refresh(app, &Hint::Everything);
                        },
                    )));
        }
        if !state.accounts.loaded && state.accounts.failure.is_none() {
            page = page.child(ui::loading(k, "Loading accounts").key("loading"));
        } else if state.accounts.loaded && state.entries.is_empty() {
            page = page.child(
                ui::card(k)
                    .child(ui::note(
                        k,
                        "No accounts yet. Add one to use an agent that needs to sign in.",
                    ))
                    .key("none"),
            );
        }
        for entry in &state.entries {
            page = page.child(account(app, k, entry));
        }
        if state.unreadable > 0 {
            page = page.child(
                ui::note(
                    k,
                    &format!(
                        "{} more can’t be shown. Update this app to see them.",
                        state.unreadable
                    ),
                )
                .key("unreadable"),
            );
        }
    } else {
        page = page.child(ui::card(k).child(ui::note(
            k,
            "This connection is limited to some projects, so it can’t see accounts. Connect with full access to manage them.",
        )).key("restricted"));
    }
    let known = |failure: &&lil_rune_core::Failure| state.agents.loaded && app.bannered(failure);
    if let Some(failure) = state.agents.failure.as_ref().filter(|f| !known(f)) {
        page = page.child(ui::failure(k, failure).key("agents-failure"));
    }
    if state.agents.loaded {
        page = page.child(agents::view(app, k).key("agents"));
    }
    page = page.children(login::view(app, k, layer).map(|el| el.key("login")));
    form::view(app, k, layer);
    page
}

fn provider_name(provider: &str) -> &str {
    match provider {
        "openai" => "OpenAI",
        "anthropic" => "Anthropic",
        "google" => "Google",
        other => other,
    }
}

/// How this account can sign in on this computer, in words.
fn standing(entry: &Entry) -> (String, String, BadgeVariant) {
    let agent = agent_name(&entry.agent);
    let status = match &entry.credential_status {
        Open::Known(status) => status,
        Open::Unknown(name) => {
            return (
                format!("Unknown ({name})"),
                "This app is older than the server and doesn’t know this state.".into(),
                BadgeVariant::Neutral,
            );
        }
    };
    match status {
        CredentialStatus::ApiKey => (
            "Key saved".into(),
            "Shared with your paired computers. Use can bill separately.".into(),
            BadgeVariant::Neutral,
        ),
        CredentialStatus::LocalLogin => (
            "Connected here".into(),
            format!("Uses {agent}’s sign-in on this computer. Check it to make sure it still works."),
            BadgeVariant::Neutral,
        ),
        CredentialStatus::CredentialConflict => (
            "Two sign-ins".into(),
            "This account has a saved key and a local sign-in. Disconnect or remove one before using it.".into(),
            BadgeVariant::Warning,
        ),
        CredentialStatus::ReauthenticationRequired if entry.is(AccountAuth::ApiKey) => (
            "Needs a key".into(),
            "Add an API key to use this account.".into(),
            BadgeVariant::Warning,
        ),
        CredentialStatus::ReauthenticationRequired => (
            "Not connected here".into(),
            "Sign in with the agent’s own program first, then connect it here.".into(),
            BadgeVariant::Warning,
        ),
        CredentialStatus::NotRequired => (
            "No sign-in needed".into(),
            String::new(),
            BadgeVariant::Neutral,
        ),
    }
}

fn account(app: &App, k: &Kit, entry: &Entry) -> El {
    let state = &app.features.accounts;
    let id = entry.account_id.clone();
    let busy = state.busy.get(&id).copied();
    let (status, detail, look) = standing(entry);
    let facts = format!(
        "{} · {} · {}",
        agent_name(&entry.agent),
        provider_name(&entry.provider),
        method_name(&entry.auth)
    );
    let head = row()
        .w_full()
        .gap(10.0)
        .items_start()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(ui::visible(&entry.name))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .w_full()
                        .wrap_anywhere(),
                )
                .child(ui::note(k, &facts)),
        )
        .child(Badge::new(status).variant(look).build(k));
    let mut card = ui::card(k)
        .key(format!("account-{id}"))
        .role("group")
        .label(ui::visible(&entry.name))
        .child(head);
    if !detail.is_empty() {
        card = card.child(ui::note(k, &detail).key("detail"));
    }
    if let Some(command) = sign_in(app, entry) {
        let copied = command.clone();
        card = card.child(
            row()
                .key("sign-in")
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text(command)
                        .font(k.ty.mono)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap_anywhere()
                        .selectable(true),
                )
                .child(
                    ui::button(
                        k,
                        "copy-sign-in",
                        "Copy command",
                        ButtonVariant::Neutral,
                        true,
                        move |app, tx| {
                            tx.copy(copied.clone());
                            app.notify("Command copied");
                        },
                    )
                    .label(format!(
                        "Copy the sign-in command for {}",
                        called(app, entry)
                    )),
                ),
        );
    }
    if let Some(failure) = state.failures.get(&id) {
        card = card.child(if failure.is("login_in_use") {
            ui::note(
                k,
                &format!(
                    "Another account already uses {}’s sign-in here. Disconnect that one first.",
                    agent_name(&entry.agent)
                ),
            )
            .role("alert")
        } else {
            ui::failure(k, failure)
        });
    }
    card = card.child(actions(app, k, entry, busy).key("actions"));
    card.children(
        agents::result(app, k, &entry.agent, Some(entry)).map(|el| el.key("check-result")),
    )
}

/// What to run in a terminal for a subscription that isn't signed in here.
/// This app never runs it, because it opens a browser as the person.
fn sign_in(app: &App, entry: &Entry) -> Option<String> {
    let waiting = entry.is(AccountAuth::Subscription)
        && matches!(
            entry.credential_status,
            Open::Known(CredentialStatus::ReauthenticationRequired)
        );
    let arguments = match entry.agent.as_str() {
        "codex" if waiting => "login",
        "claude" if waiting => "auth login --claudeai",
        _ => return None,
    };
    let program = connection::program(app, &entry.agent).map_or_else(
        || entry.agent.clone(),
        |path| {
            let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
            if path.chars().all(plain) {
                path
            } else {
                format!("'{}'", path.replace('\'', "'\\''"))
            }
        },
    );
    Some(format!("{program} {arguments}"))
}

fn actions(app: &App, k: &Kit, entry: &Entry, busy: Option<&'static str>) -> El {
    let idle = busy.is_none();
    let id = &entry.account_id;
    let save = idle && app.allows(ACCOUNT_SAVE, None);
    // Everything but removal needs an agent and method this app understands.
    let familiar = entry
        .auth
        .known()
        .is_some_and(|auth| super::methods_for(&entry.agent).contains(&auth));
    let mut line = row().w_full().gap(8.0).flex_wrap();
    let called = called(app, entry);
    let named = |key: &str, label: &str, verb: &str, variant, enabled, press: Press| {
        ui::button(
            k,
            &format!("{key}-{id}"),
            label,
            variant,
            enabled,
            move |app, _| press(app),
        )
        .label(format!("{verb} {called}"))
    };
    if familiar && entry.is(AccountAuth::Subscription) {
        let may = idle && app.allows(ACCOUNT_BIND, None);
        let conflicted = matches!(
            entry.credential_status,
            Open::Known(CredentialStatus::CredentialConflict)
        );
        let account = entry.clone();
        line = line.child(if entry.bound() || conflicted {
            named(
                "bind",
                "Disconnect here",
                "Disconnect",
                ButtonVariant::Neutral,
                may,
                Box::new(move |app| bind(app, &account, false)),
            )
        } else {
            named(
                "bind",
                "Use this computer’s sign-in",
                "Use this computer’s sign-in for",
                ButtonVariant::Neutral,
                may,
                Box::new(move |app| bind(app, &account, true)),
            )
        });
    }
    if familiar && entry.is(AccountAuth::ApiKey) {
        let has_key = matches!(
            entry.credential_status,
            Open::Known(CredentialStatus::ApiKey)
        );
        let account = id.clone();
        let verb = if has_key { "Replace key" } else { "Add key" };
        line = line.child(named(
            "key",
            verb,
            &format!("{verb} for"),
            ButtonVariant::Neutral,
            save,
            Box::new(move |app| form::edit(app, &account, form::Purpose::Key)),
        ));
        if has_key {
            let account = entry.clone();
            line = line.child(named(
                "clear-key",
                "Remove key",
                "Remove key for",
                ButtonVariant::Ghost,
                save,
                Box::new(move |app| ask_clear(app, &account)),
            ));
        }
    }
    if familiar {
        if !entry.is(AccountAuth::None) {
            line = line.child(agents::check_button(
                app,
                k,
                &entry.agent,
                Some((id, &called)),
                idle,
            ));
        }
        let account = id.clone();
        line = line.child(named(
            "rename",
            "Rename",
            "Rename",
            ButtonVariant::Ghost,
            save,
            Box::new(move |app| form::edit(app, &account, form::Purpose::Rename)),
        ));
    }
    let account = entry.clone();
    line.child(named(
        "remove",
        "Remove",
        "Remove",
        ButtonVariant::Ghost,
        idle && app.allows(ACCOUNT_REMOVE, None),
        Box::new(move |app| ask_remove(app, &account)),
    ))
    .children(busy.map(|words| {
        row()
            .key("busy")
            .h(24.0)
            .center_y()
            .role("status")
            .label(words)
            .child(ui::note(k, words).a11y_hidden())
    }))
}

/// What to call an account where only its name is heard. Two agents can each
/// have an account with the same name.
fn called(app: &App, entry: &Entry) -> String {
    let name = ui::visible(&entry.name);
    let twins = app.features.accounts.entries.iter();
    if twins
        .filter(|other| ui::visible(&other.name) == name)
        .count()
        < 2
    {
        return name;
    }
    let (agent, method) = (agent_name(&entry.agent), method_name(&entry.auth));
    format!("{name}, {agent}, {method}")
}

type Press = Box<dyn Fn(&mut App)>;

fn bind(app: &mut App, entry: &Entry, connected: bool) {
    let id = entry.account_id.clone();
    let (busy, label) = if connected {
        (
            "Connecting…",
            format!("Connect “{}” here", ui::visible(&entry.name)),
        )
    } else {
        (
            "Disconnecting…",
            format!("Disconnect “{}” here", ui::visible(&entry.name)),
        )
    };
    app.features.accounts.busy.insert(id.clone(), busy);
    let input = BindAccount {
        request_id: fresh_id(),
        account_id: id.clone(),
        connected,
    };
    app.send(ACCOUNT_BIND, input, None, label, move |app, result| {
        settled(app, &id, result);
    });
}

fn ask_clear(app: &mut App, entry: &Entry) {
    let account = entry.clone();
    app.ask(Confirm {
        title: format!("Remove the key for “{}”?", ui::visible(&entry.name)),
        body: "The key is deleted here and on every paired computer. Conversations that use this account can’t continue until you add a key again. Tasks that use it fail until then, and each failed start counts as a run. The key still works at the provider until you revoke it there.".into(),
        action: "Remove key".into(),
        danger: true,
        run: Box::new(move |app| form::clear_key(app, &account)),
    });
}

/// What removing an account breaks, before it happens.
fn consequences(app: &App, entry: &Entry) -> String {
    let count = app
        .shared
        .threads
        .iter()
        .filter(|thread| thread.account_id.as_deref() == Some(&entry.account_id))
        .count();
    let mut words = match count {
        0 => "Conversations that use this account can’t continue, here or on paired computers."
            .into(),
        1 => "1 conversation uses this account and can’t continue, here or on paired computers."
            .into(),
        _ => format!(
            "{count} conversations use this account and can’t continue, here or on paired computers."
        ),
    };
    let default = app
        .shared
        .preferences
        .as_ref()
        .is_some_and(|p| p.default_account_id.as_deref() == Some(&entry.account_id));
    if default {
        words += " New conversations lose their default account.";
    }
    if entry.is(AccountAuth::ApiKey) {
        words += " Tasks that use it will fail, and each failed start counts as a run.";
        words +=
            " Its saved key is deleted, but still works at the provider until you revoke it there.";
    } else if entry.is(AccountAuth::Subscription) {
        words += &format!(" {} itself stays signed in.", agent_name(&entry.agent));
    }
    words + " This can’t be undone. Adding it again makes a new account."
}

fn ask_remove(app: &mut App, entry: &Entry) {
    let (id, name) = (entry.account_id.clone(), ui::visible(&entry.name));
    let body = consequences(app, entry);
    app.ask(Confirm {
        title: format!("Remove “{name}”?"),
        body,
        action: "Remove account".into(),
        danger: true,
        run: Box::new(move |app| {
            app.focus = Some("add-account".into());
            app.features.accounts.busy.insert(id.clone(), "Removing…");
            let input = RemoveAccount {
                request_id: fresh_id(),
                account_id: id.clone(),
            };
            let label = format!("Remove the account “{name}”");
            app.send(ACCOUNT_REMOVE, input, None, label, move |app, result| {
                if settled(app, &id, result).is_some() {
                    app.notify(format!("“{name}” was removed"));
                }
                // Removing an account can clear the shared default.
                app.features.accounts.preferences.gate.reset();
                super::load_preferences(app);
            });
        }),
    });
}
