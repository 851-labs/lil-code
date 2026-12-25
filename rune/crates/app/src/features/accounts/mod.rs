//! Agents, accounts and shared preferences.
//!
//! This feature loads `app.shared.accounts`, `agents` and `preferences` for
//! everyone. Models are inspected only on request, because that can start a
//! provider's program. See [`inspect`] and [`State::models`].

mod agents;
mod form;
mod general;
mod list;
mod login;
mod shortcuts;
#[cfg(test)]
mod tests;

use crate::{App, Hint, Route, Section, app::EMPTY, app::Outcome};
use lil_rune_core::{
    Failure, Gate, Prepared, fresh_id,
    model::{self, Open},
    protocol::{
        Account, AccountAuth, Agent, CredentialStatus, Preferences, SetPreference,
        methods::{ACCOUNT_LIST, AGENT_LIST, PREFERENCES_READ, PREFERENCES_SET},
    },
};
use rune::{Cx, El};
use rune_kit::Kit;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

pub use agents::{InspectedModel, Inspection, inspect};
pub use shortcuts::{Action, command, place};

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "account.list",
    "account.save",
    "account.bind",
    "account.remove",
    "agent.list",
    "agent.inspect",
    "preferences.read",
    "preferences.set",
    "remote.login.start",
    "remote.login.read",
    "remote.login.cancel",
];

/// One list this feature loads for everyone.
#[derive(Default)]
struct Loading {
    gate: Gate,
    loaded: bool,
    failure: Option<Failure>,
}

impl Loading {
    /// Record a finished read. `None` means the reply is stale.
    fn finish<T>(&mut self, ticket: u64, result: Outcome<T>) -> Option<(Option<T>, bool)> {
        let again = self.gate.finish(ticket)?;
        let value = match result {
            Ok(value) => {
                self.loaded = true;
                self.failure = None;
                Some(value)
            }
            Err(failure) => {
                self.failure = Some(failure);
                None
            }
        };
        Some((value, again))
    }
}

/// An account as listed, keeping sign-in methods this build doesn't know.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    account_id: String,
    name: String,
    agent: String,
    provider: String,
    auth: Open<AccountAuth>,
    credential_status: Open<CredentialStatus>,
}

impl Entry {
    /// The strict type that other features read, when everything is familiar.
    fn account(&self) -> Option<Account> {
        let (Open::Known(auth), Open::Known(status)) = (&self.auth, &self.credential_status) else {
            return None;
        };
        Some(Account {
            account_id: self.account_id.clone(),
            name: self.name.clone(),
            agent: self.agent.clone(),
            provider: self.provider.clone(),
            auth: *auth,
            credential_status: status.clone(),
        })
    }

    fn is(&self, auth: AccountAuth) -> bool {
        self.auth.known() == Some(auth)
    }

    fn bound(&self) -> bool {
        matches!(
            self.credential_status,
            Open::Known(CredentialStatus::LocalLogin)
        )
    }

    /// What an inspection depends on. When it changes, the result is old.
    fn access(&self) -> String {
        let status = match &self.credential_status {
            Open::Known(status) => serde_json::to_string(status).unwrap_or_default(),
            Open::Unknown(name) => name.clone(),
        };
        format!("{} {status}", self.agent)
    }
}

#[derive(Deserialize)]
struct RawAccounts {
    accounts: Vec<Value>,
}

#[derive(Deserialize)]
struct RawAgents {
    agents: Vec<Value>,
}

/// Preference changes, sent one at a time so they land in order.
#[derive(Default)]
struct Changes {
    queue: VecDeque<(String, Option<String>)>,
    sending: bool,
    failure: Option<Failure>,
}

#[derive(Default)]
pub struct State {
    accounts: Loading,
    agents: Loading,
    preferences: Loading,
    entries: Vec<Entry>,
    /// Entries too unfamiliar to show at all.
    unreadable: usize,
    changes: Changes,
    general: general::Form,
    recorders: shortcuts::Recorders,
    form: form::Form,
    /// Commands in flight and their last failure, by account.
    busy: BTreeMap<String, &'static str>,
    failures: BTreeMap<String, Failure>,
    checks: agents::Checks,
    login: login::Login,
}

impl State {
    pub fn settled(&mut self) {
        super::clear(&mut self.changes.failure);
        self.failures.retain(|_, failure| !failure.uncertain());
        self.login.settled();
    }

    /// Drop everything loaded from a server. Typed keys are wiped, and other
    /// words stay.
    pub fn forget(&mut self) {
        let mut form = std::mem::take(&mut self.form);
        form.forget();
        let mut login = std::mem::take(&mut self.login);
        login.forget();
        *self = Self {
            form,
            login,
            general: std::mem::take(&mut self.general),
            ..Self::default()
        };
    }

    /// Drop the sign-in and the open form.
    pub fn hide(&mut self) {
        self.form = form::Form::default();
        self.login = login::Login::default();
    }

    /// Drop what was typed for the last server too.
    pub fn leave(&mut self) {
        *self = Self::default();
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.account_id == id)
    }
}

/// Whether the form for an account is open.
pub fn editing(app: &App) -> bool {
    app.features.accounts.form.is_open()
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    // Accounts and preferences belong to no project.
    if *hint != Hint::Everything {
        return;
    }
    load_agents(app);
    load_accounts(app);
    load_preferences(app);
    login::resume(app);
    if app.route == Route::Settings(Section::Accounts) {
        login::load_devices(app);
    }
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    let section = match app.route {
        Route::Settings(section) => Some(section),
        _ => None,
    };
    if section != Some(Section::Accounts) {
        // An abandoned key must not wait behind another screen.
        form::close(app);
    }
    if !matches!(section, Some(Section::General | Section::Accounts)) || app.api.is_none() {
        return;
    }
    let state = &app.features.accounts;
    let (agents, accounts, preferences) = (
        state.agents.failure.is_some(),
        state.accounts.failure.is_some(),
        state.preferences.failure.is_some(),
    );
    if agents {
        load_agents(app);
    }
    if accounts {
        load_accounts(app);
    }
    if preferences {
        load_preferences(app);
    }
    if section == Some(Section::Accounts) {
        login::load_devices(app);
    }
}

/// Settings › General.
pub fn general(app: &App, k: &Kit, _cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    general::view(app, k, layer)
}

/// Settings › Accounts.
pub fn section(app: &App, k: &Kit, _cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    list::view(app, k, layer)
}

/// Whether this connection may read account and preference lists.
fn sees_accounts(app: &App) -> bool {
    app.api.as_ref().is_some_and(|api| api.unfiltered())
        && app.allows(ACCOUNT_LIST, None)
        && app.allows(PREFERENCES_READ, None)
}

/// Whether agents, accounts and defaults were read, so that a missing one is really
/// missing. `None` while the first answers are due.
pub fn known(app: &App) -> Option<bool> {
    let state = &app.features.accounts;
    let mut waiting = false;
    for (allowed, list) in [
        (app.allows(AGENT_LIST, None), &state.agents),
        (sees_accounts(app), &state.accounts),
        (sees_accounts(app), &state.preferences),
    ] {
        if allowed && !list.loaded {
            if list.failure.is_some() {
                return Some(false);
            }
            waiting = true;
        }
    }
    (!waiting).then_some(true)
}

fn load_agents(app: &mut App) {
    if !app.allows(AGENT_LIST, None) {
        return;
    }
    let Some(ticket) = app.features.accounts.agents.gate.begin() else {
        return;
    };
    app.load(AGENT_LIST, EMPTY, None, move |app, result| {
        let state = &mut app.features.accounts;
        let Some((value, again)) = state.agents.finish::<RawAgents>(ticket, result) else {
            return;
        };
        if let Some(raw) = value {
            app.shared.agents = raw
                .agents
                .iter()
                .filter_map(|value| model::read::<Agent>(value).ok())
                .collect();
        }
        if again {
            load_agents(app);
        }
    });
}

fn load_accounts(app: &mut App) {
    if !sees_accounts(app) {
        return;
    }
    let Some(ticket) = app.features.accounts.accounts.gate.begin() else {
        return;
    };
    app.load(ACCOUNT_LIST, EMPTY, None, move |app, result| {
        let state = &mut app.features.accounts;
        let Some((value, again)) = state.accounts.finish::<RawAccounts>(ticket, result) else {
            return;
        };
        if let Some(raw) = value {
            show_accounts(app, &raw.accounts);
        }
        if again {
            load_accounts(app);
        }
    });
}

fn show_accounts(app: &mut App, raw: &[Value]) {
    let entries: Vec<Entry> = raw
        .iter()
        .filter_map(|value| model::read(value).ok())
        .collect();
    let state = &mut app.features.accounts;
    state.unreadable = raw.len() - entries.len();
    let before = std::mem::take(&mut state.entries);
    for old in &before {
        let now = entries.iter().find(|new| new.account_id == old.account_id);
        if now.is_none_or(|new| new.access() != old.access()) {
            state.checks.outdate(&old.account_id);
            state.failures.remove(&old.account_id);
        }
    }
    app.shared.accounts = entries.iter().filter_map(Entry::account).collect();
    state.entries = entries;
}

fn load_preferences(app: &mut App) {
    if !sees_accounts(app) {
        return;
    }
    let Some(ticket) = app.features.accounts.preferences.gate.begin() else {
        return;
    };
    app.load(PREFERENCES_READ, EMPTY, None, move |app, result| {
        let state = &mut app.features.accounts;
        let Some((value, again)) = state.preferences.finish::<Preferences>(ticket, result) else {
            return;
        };
        if let Some(preferences) = value {
            show_preferences(app, preferences);
        }
        if again {
            load_preferences(app);
        }
    });
}

fn show_preferences(app: &mut App, preferences: Preferences) {
    app.shared.preferences = Some(preferences);
    general::sync(app);
    shortcuts::sync(app);
}

/// Preferences with the changes still being sent on top.
fn effective(app: &App) -> Option<Preferences> {
    let mut preferences = app.shared.preferences.clone()?;
    for (key, value) in &app.features.accounts.changes.queue {
        let value = value.clone();
        match key.as_str() {
            "theme" => preferences.theme = value.unwrap_or_else(|| "system".into()),
            "defaultAgent" => preferences.default_agent = value,
            "defaultModel" => preferences.default_model = value,
            "defaultAccountId" => preferences.default_account_id = value,
            key => {
                let Some(action) = key.strip_prefix("shortcut.") else {
                    continue;
                };
                match value {
                    Some(value) => preferences.shortcuts.insert(action.into(), value),
                    None => preferences.shortcuts.remove(action),
                };
            }
        }
    }
    Some(preferences)
}

/// Change shared preferences in this order. `None` resets a key: the protocol
/// wants an explicit null for that and refuses an omitted value.
fn change(app: &mut App, changes: impl IntoIterator<Item = (String, Option<String>)>) {
    let state = &mut app.features.accounts;
    state.changes.failure = None;
    state.changes.queue.extend(changes);
    send_next(app);
}

/// The connection ends. Changes that were never sent won't be.
pub fn ending(app: &mut App) {
    let changes = &app.features.accounts.changes;
    if changes.queue.len() > usize::from(changes.sending) {
        app.notify("The connection ended before all your settings were saved. Check them.");
    }
}

fn named(key: &str) -> &'static str {
    match key {
        "theme" => "Change the theme",
        "defaultAgent" => "Change the default agent",
        "defaultModel" => "Change the default model",
        "defaultAccountId" => "Change the default account",
        _ => "Change a shortcut",
    }
}

fn send_next(app: &mut App) {
    let changes = &mut app.features.accounts.changes;
    if changes.sending {
        return;
    }
    let Some((key, value)) = changes.queue.front().cloned() else {
        return;
    };
    changes.sending = true;
    let label = named(&key);
    let input = SetPreference {
        request_id: fresh_id(),
        key,
        value,
    };
    app.send(PREFERENCES_SET, input, None, label, |app, result| {
        let state = &mut app.features.accounts;
        state.changes.sending = false;
        // A read that started before this change would bring the old value back.
        state.preferences.gate.reset();
        match result {
            Ok(preferences) => {
                state.changes.queue.pop_front();
                show_preferences(app, preferences);
            }
            Err(failure) => {
                // Later changes may depend on the one that failed.
                let unsent: Vec<_> = state.changes.queue.drain(..).skip(1).collect();
                state.changes.failure = Some(failure);
                for (key, _) in unsent {
                    app.notify(format!(
                        "Not saved: {}. The change before it wasn’t confirmed or was refused. Check your settings, then choose again.",
                        named(&key)
                    ));
                }
            }
        }
        load_preferences(app);
        send_next(app);
    });
}

/// Run one command at a time per account and show its failure on the card.
/// A retry confirmed this command.
pub fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    login::resumed(app, item, value);
}

fn settled<T>(app: &mut App, account_id: &str, result: Outcome<T>) -> Option<T> {
    let state = &mut app.features.accounts;
    state.busy.remove(account_id);
    state.accounts.gate.reset();
    let value = match result {
        Ok(value) => {
            state.failures.remove(account_id);
            Some(value)
        }
        Err(failure) => {
            state.failures.insert(account_id.to_owned(), failure);
            None
        }
    };
    load_accounts(app);
    value
}

/// An agent's product name. Unfamiliar ones keep the server's name.
pub fn agent_name(agent: &str) -> &str {
    match agent {
        "codex" => "Codex",
        "claude" => "Claude Code",
        "opencode" => "OpenCode",
        "gemini" => "Gemini CLI",
        "antigravity" => "Antigravity",
        "fake" => "Test agent",
        other => other,
    }
}

/// How accounts for this agent can sign in. Empty for unfamiliar agents.
fn methods_for(agent: &str) -> &'static [AccountAuth] {
    match agent {
        "codex" => &[AccountAuth::Subscription, AccountAuth::ApiKey],
        "claude" => &[AccountAuth::Subscription],
        "opencode" | "gemini" | "antigravity" => &[AccountAuth::ApiKey],
        "fake" => &[AccountAuth::None],
        _ => &[],
    }
}

fn method_name(auth: &Open<AccountAuth>) -> String {
    match auth {
        Open::Known(AccountAuth::Subscription) => "Subscription".into(),
        Open::Known(AccountAuth::ApiKey) => "API key".into(),
        Open::Known(AccountAuth::None) => "No sign-in".into(),
        Open::Unknown(name) => format!("Unknown sign-in ({name})"),
    }
}

/// How using an account is paid for.
pub fn billing(auth: AccountAuth) -> String {
    match auth {
        AccountAuth::Subscription => "Subscription",
        AccountAuth::ApiKey => "API key, billed separately",
        AccountAuth::None => "No sign-in",
    }
    .into()
}
