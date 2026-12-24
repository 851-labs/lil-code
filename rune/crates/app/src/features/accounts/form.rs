//! Add an account, rename it or replace its key.
//!
//! A typed key stays in Rune's secure entry, which is wiped when it's sent or
//! the form closes for any reason. It leaves in one `account.save`, is never
//! written to disk, and may stay in freed memory until something reuses it.

use super::{Entry, agent_name, method_name, methods_for, settled};
use crate::ui::Marked as _;
use crate::{App, app::Outcome, ui};
use lil_rune_core::{
    Failure, fresh_id,
    model::Open,
    protocol::{Account, AccountAuth, SaveAccount, methods::ACCOUNT_SAVE},
};
use rune::{El, SecretInput, TextEdit, Tx, col, row};
use rune_kit::{
    ButtonVariant, Checkbox, Dialog, Kit, SegmentedControl, Select, SelectAppearance, SelectOption,
    SelectState, TextInput,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Purpose {
    #[default]
    Add,
    Rename,
    Key,
}

#[derive(Default)]
pub(super) struct Form {
    open: bool,
    purpose: Purpose,
    account_id: Option<String>,
    agent: String,
    auth: Option<AccountAuth>,
    name: TextEdit,
    key: SecretInput,
    /// The person agreed that the provider can charge for this key.
    billing: bool,
    /// The person agreed that every paired computer gets this key.
    sharing: bool,
    sending: bool,
    /// The request this form is waiting for.
    request: Option<String>,
    name_problem: Option<&'static str>,
    key_problem: Option<&'static str>,
    failure: Option<Failure>,
    picker: SelectState,
}

impl Form {
    /// The connection ended. A key and the consent for it go with it. So does
    /// a form that was sent: its answer is said, and sending it again could
    /// make a second account.
    pub fn forget(&mut self) {
        if self.sending {
            *self = Self::default();
            return;
        }
        if !self.key.is_empty() {
            self.key_problem =
                Some("The connection ended, so the key was cleared. Enter it and agree again.");
        }
        self.key.clear_and_hide();
        self.billing = false;
        self.sharing = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    #[cfg(test)]
    pub fn agreed(&self) -> bool {
        self.billing || self.sharing
    }

    fn takes_key(&self) -> bool {
        self.purpose != Purpose::Rename && self.auth == Some(AccountAuth::ApiKey)
    }
}

/// Close the form and wipe what was typed.
pub(super) fn close(app: &mut App) {
    app.features.accounts.form = Form::default();
}

/// Close the form this request came from. The person may have opened another.
fn close_sent(app: &mut App, request: &str) {
    if app.features.accounts.form.request.as_deref() == Some(request) {
        close(app);
    }
}

pub(super) fn add(app: &mut App) {
    // Prefer an agent that's set up here. Any known one can be added, since
    // another paired computer may run it.
    let agent = addable(app)
        .find(|(agent, available)| *available && *agent != "fake")
        .or_else(|| addable(app).next())
        .map(|(agent, _)| agent.to_owned());
    let Some(agent) = agent else { return };
    app.features.accounts.form = Form {
        open: true,
        auth: methods_for(&agent).first().copied(),
        agent,
        ..Form::default()
    };
}

pub(super) fn edit(app: &mut App, id: &str, purpose: Purpose) {
    let Some(entry) = app.features.accounts.entry(id).cloned() else {
        return;
    };
    app.features.accounts.form = Form {
        open: true,
        purpose,
        account_id: Some(entry.account_id),
        agent: entry.agent,
        auth: entry.auth.known(),
        name: TextEdit::new(entry.name),
        ..Form::default()
    };
}

/// Agents this app can add an account for, real ones first.
fn addable(app: &App) -> impl Iterator<Item = (&str, bool)> {
    let known = |fake: bool| {
        app.shared
            .agents
            .iter()
            .filter(move |item| {
                !methods_for(&item.agent).is_empty() && (item.agent == "fake") == fake
            })
            .map(|item| (item.agent.as_str(), item.available))
    };
    known(false).chain(known(true))
}

pub(super) fn can_add(app: &App) -> bool {
    app.allows(ACCOUNT_SAVE, None) && addable(app).next().is_some()
}

fn check_name(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("Enter a name.")
    } else if name.len() > 120 {
        Some("Use a shorter name.")
    } else if name.chars().any(char::is_control) {
        Some("Use plain text for the name.")
    } else {
        None
    }
}

/// The server's rule for keys, checked here so a typo keeps the field.
fn check_key(key: &str) -> Option<&'static str> {
    if key.is_empty() {
        Some("Enter the API key.")
    } else if key.len() > 4096 {
        Some("That’s too long to be an API key.")
    } else if !key.bytes().all(|b| b.is_ascii_graphic()) {
        Some("An API key can’t contain spaces or special characters.")
    } else {
        None
    }
}

fn submit(app: &mut App) {
    let form = &mut app.features.accounts.form;
    let takes_key = form.takes_key();
    if !form.open || form.sending || (takes_key && !(form.billing && form.sharing)) {
        return;
    }
    let mut name = form.name.text.trim().to_owned();
    if form.purpose == Purpose::Key {
        // It could have been renamed elsewhere since the form opened.
        let id = form.account_id.as_deref();
        let mut entries = app.features.accounts.entries.iter();
        if let Some(entry) = entries.find(|entry| Some(entry.account_id.as_str()) == id) {
            name.clone_from(&entry.name);
        }
    }
    let form = &mut app.features.accounts.form;
    form.name_problem = check_name(&name);
    form.key_problem = takes_key
        .then(|| form.key.expose_secret(check_key))
        .flatten();
    if form.name_problem.is_some() || form.key_problem.is_some() {
        return;
    }
    let credential = takes_key.then(|| form.key.take_secret().expose_secret(ToOwned::to_owned));
    form.key.clear_and_hide();
    let request = fresh_id();
    form.sending = true;
    form.request = Some(request.clone());
    form.failure = None;
    let label = match form.purpose {
        Purpose::Add => format!("Add the account “{name}”"),
        Purpose::Rename => format!("Rename the account to “{name}”"),
        Purpose::Key => format!("Replace the key for “{name}”"),
    };
    let input = SaveAccount {
        request_id: request.clone(),
        account_id: form.account_id.clone(),
        name,
        agent: form.agent.clone(),
        // Unknown methods can't reach this form, so this is always explicit.
        auth: form.auth,
        credential,
        clear_credential: false,
    };
    app.send(
        ACCOUNT_SAVE,
        input,
        None,
        label,
        move |app, result: Outcome<Account>| match result {
            Ok(account) => {
                close_sent(app, &request);
                app.notify("Account saved");
                settled(app, &account.account_id, Ok(()));
            }
            // The recovery bar holds the exact request. A second one from
            // this form could make a second account.
            Err(failure) if failure.uncertain() => {
                close_sent(app, &request);
                app.features.accounts.accounts.gate.reset();
                super::load_accounts(app);
            }
            Err(failure) if app.features.accounts.form.request.as_ref() != Some(&request) => {
                app.notify(format!("The account wasn’t saved. {failure}"));
            }
            Err(failure) => {
                let form = &mut app.features.accounts.form;
                form.sending = false;
                form.request = None;
                if failure.is("duplicate_account") {
                    form.name_problem = Some("This agent already has an account with that name.");
                } else {
                    form.failure = Some(failure);
                }
                if form.takes_key() {
                    form.key_problem =
                        Some("The key was cleared when it was sent. Enter it again.");
                }
            }
        },
    );
}

/// Delete the saved key from every paired computer but keep the account.
pub(super) fn clear_key(app: &mut App, entry: &Entry) {
    let id = entry.account_id.clone();
    // It could have been renamed elsewhere while the question was open.
    let entry = &app.features.accounts.entry(&id).unwrap_or(entry).clone();
    app.features
        .accounts
        .busy
        .insert(id.clone(), "Removing key…");
    let input = SaveAccount {
        request_id: fresh_id(),
        account_id: Some(id.clone()),
        name: entry.name.clone(),
        agent: entry.agent.clone(),
        auth: entry.auth.known(),
        credential: None,
        clear_credential: true,
    };
    let label = format!("Remove the key for “{}”", ui::visible(&entry.name));
    app.send(ACCOUNT_SAVE, input, None, label, move |app, result| {
        if settled(app, &id, result).is_some() {
            app.say.push("Key removed".into());
            app.pass(format!("clear-key-{id}"), format!("key-{id}"));
        }
    });
}

fn choose_agent(app: &mut App, agent: &str) {
    let form = &mut app.features.accounts.form;
    form.agent = agent.to_owned();
    choose_method(app, methods_for(agent).first().copied());
}

/// A key and the consent for it belong to one choice of agent and method.
fn choose_method(app: &mut App, auth: Option<AccountAuth>) {
    let form = &mut app.features.accounts.form;
    form.auth = auth;
    form.key.clear_and_hide();
    form.billing = false;
    form.sharing = false;
    form.key_problem = None;
    form.failure = None;
}

pub(super) fn view(app: &App, k: &Kit, layer: &mut Vec<El>) {
    let form = &app.features.accounts.form;
    if !form.open {
        return;
    }
    let (title, action) = match form.purpose {
        Purpose::Add => ("Add account", "Add"),
        Purpose::Rename => ("Rename account", "Rename"),
        Purpose::Key => ("Replace API key", "Save key"),
    };
    // The picker's menu must sit above the dialog that holds it.
    let mut above = vec![];
    let mut body = col().w_full().gap(16.0);
    if let Some(failure) = &form.failure {
        body = body.child(ui::failure(k, failure).key("form-failure"));
    }
    if form.purpose == Purpose::Add {
        body = body.child(agent_picker(app, k, form, &mut above).key("form-agent"));
        body = body.children(method_picker(k, form).map(|el| el.key("form-method")));
    }
    if form.purpose == Purpose::Key {
        body = body.child(ui::note(
            k,
            &format!(
                "“{}” keeps its conversations. New messages use the new key.",
                form.name.text
            ),
        ));
    } else {
        body = body.child(
            ui::Field::new(
                "Name",
                TextInput::new(&form.name)
                    .label("Name")
                    .placeholder("Work")
                    .width(None)
                    .invalid(form.name_problem.is_some())
                    .read_only(form.sending)
                    .on_edit(|app: &mut App| &mut app.features.accounts.form.name)
                    .on_submit(|app: &mut App, _: &mut Tx| submit(app))
                    .build(k),
            )
            .error(form.name_problem)
            .build(k)
            .key("form-name"),
        );
    }
    if form.takes_key() {
        body = body.child(key_fields(k, form).key("form-key"));
    } else if form.purpose == Purpose::Add {
        body = body.child(ui::note(k, &sign_in_note(form)).key("form-note"));
    }
    let ready = !form.sending && (!form.takes_key() || (form.billing && form.sharing));
    // In a small window the second box can be scrolled out of view.
    let hint = (form.takes_key() && !(form.billing && form.sharing)).then(|| {
        ui::note(
            k,
            if form.billing || form.sharing {
                "Tick the other box to continue."
            } else {
                "Tick both boxes to continue."
            },
        )
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .key("form-hint")
    });
    let footer = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .justify_end()
        .children(hint)
        .child(ui::button(
            k,
            "account-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            true,
            |app, _| close(app),
        ))
        .child(ui::button(
            k,
            "account-save",
            if form.sending { "Saving…" } else { action },
            ButtonVariant::Contrast,
            ready && app.allows(ACCOUNT_SAVE, None),
            |app, _| submit(app),
        ));
    Dialog::new("account-form", title)
        .open(true)
        .child(body)
        .footer(footer)
        .width(460.0)
        .fit()
        .body_scrollable(true)
        .body_padded(true)
        // Cancel and Escape both close it. The corner button is too small a target.
        .close_button(false)
        .on_close(|app: &mut App| close(app))
        .build(k, layer);
    layer.extend(above);
}

fn agent_picker(app: &App, k: &Kit, form: &Form, layer: &mut Vec<El>) -> El {
    let options = addable(app).map(|(agent, available)| {
        let option = SelectOption::new(agent, agent_name(agent));
        if available {
            option
        } else {
            option.detail("Not set up here")
        }
    });
    ui::field(
        k,
        "Agent",
        Select::options("account-agent", options)
            .marked(k)
            .current(Some(&form.agent))
            .open_state(&form.picker, |app: &mut App| {
                &mut app.features.accounts.form.picker
            })
            .appearance(SelectAppearance::Field)
            .fill()
            .label("Agent")
            .disabled(form.sending)
            .on_choose(|app: &mut App, agent: &str, _: &mut Tx| choose_agent(app, agent))
            .build(k, layer),
    )
}

/// Only shown when there's a choice.
fn method_picker(k: &Kit, form: &Form) -> Option<El> {
    let methods = methods_for(&form.agent);
    if methods.len() < 2 {
        return None;
    }
    let names: Vec<_> = methods
        .iter()
        .map(|auth| method_name(&Open::Known(*auth)))
        .collect();
    let selected = methods.iter().position(|auth| Some(*auth) == form.auth);
    let sending = form.sending;
    Some(ui::field(
        k,
        "How it signs in",
        SegmentedControl::new(&names, selected)
            .label("How it signs in")
            .aria_disabled(sending)
            .on_pick(move |app: &mut App, index: usize, _: &mut Tx| {
                if !sending {
                    choose_method(app, methods.get(index).copied());
                }
            })
            .build(k)
            .key("account-method"),
    ))
}

fn sign_in_note(form: &Form) -> String {
    match form.auth {
        Some(AccountAuth::Subscription) => format!(
            "Uses the subscription you’re signed in to with {}’s own program. You connect it after adding. No password or token is copied.",
            agent_name(&form.agent)
        ),
        _ => "For trying things out. It needs no sign-in and contacts no provider.".into(),
    }
}

fn key_fields(k: &Kit, form: &Form) -> El {
    let agent = agent_name(&form.agent);
    let charge = if form.agent == "codex" {
        "Using this key can cost money. It’s billed separately from any ChatGPT subscription."
    } else {
        "Using this key can cost money. The provider bills it separately."
    };
    col()
        .w_full()
        .gap(16.0)
        .child(
            ui::Field::new("API key", TextInput::new(form.key.as_secure_edit())
                        .secure()
                        .label("API key")
                        .placeholder("Paste the key")
                        .width(None)
                        .invalid(form.key_problem.is_some())
                        .read_only(form.sending)
                        .on_edit(|app: &mut App| {
                            app.features.accounts.form.key.as_secure_edit_mut()
                        })
                        .on_submit(|app: &mut App, _: &mut Tx| submit(app))
                        .build(k)
                        .key("account-key")).error(form.key_problem)
                .build(k),
        )
        .child(
            Checkbox::new(form.billing)
                .label(charge)
                .wrap()
                .aria_disabled(form.sending)
                .on_toggle(|app: &mut App| {
                    let form = &mut app.features.accounts.form;
                    form.billing = !form.billing;
                })
                .build(k)
                .key("consent-billing"),
        )
        .child(
            Checkbox::new(form.sharing)
                .label(format!(
                    "Share this key with all my paired computers, now and later, so {agent} works there too."
                ))
                .wrap()
                .aria_disabled(form.sending)
                .on_toggle(|app: &mut App| {
                    let form = &mut app.features.accounts.form;
                    form.sharing = !form.sharing;
                })
                .build(k)
                .key("consent-sharing"),
        )
}

#[cfg(test)]
impl Form {
    pub(super) fn open(&self) -> bool {
        self.open
    }

    pub(super) fn key_is_empty(&self) -> bool {
        self.key.is_empty()
    }

    pub(super) fn refused(&self) -> bool {
        self.name_problem.is_some() && !self.sending
    }
}

/// Return in a field submits too, so try that path without a button.
#[cfg(test)]
pub(super) fn submit_for_test(app: &mut App) {
    submit(app);
}

#[cfg(test)]
pub(super) fn submit_and_open_another(app: &mut App) {
    submit(app);
    close(app);
    add(app);
}

#[cfg(test)]
pub(super) fn consent_for_test(app: &mut App) {
    let form = &mut app.features.accounts.form;
    (form.billing, form.sharing) = (true, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_names_follow_the_servers_rules() {
        assert!(check_key("sk-test_123.~").is_none());
        for bad in ["", "has space", "newline\n", "ключ"] {
            assert!(check_key(bad).is_some(), "{bad:?}");
        }
        assert!(check_key(&"x".repeat(4096)).is_none());
        assert!(check_key(&"x".repeat(4097)).is_some());
        assert!(check_name("Work").is_none() && check_name("").is_some());
        assert!(check_name(&"é".repeat(61)).is_some());
    }
}
