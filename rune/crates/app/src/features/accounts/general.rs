//! Settings › General: appearance, defaults for new conversations, shortcuts.
//! All of it is shared with the person's other apps and computers.

use super::{Entry, agent_name, agents, change, effective, inspect, shortcuts};
use crate::choices::Choices;
use crate::ui::Says as _;
use crate::{App, app::Hint, ui};
use lil_rune_core::protocol::{
    AccountAuth, Preferences,
    methods::{AGENT_INSPECT, PREFERENCES_SET},
};
use rune::{El, TextEdit, Tx, col, row};
use rune_kit::{
    ButtonVariant, Callout, Kit, SegmentedControl, SelectAppearance, SelectOption, SelectState,
    TextInput,
};

const THEMES: [(&str, &str); 3] = [("system", "System"), ("light", "Light"), ("dark", "Dark")];

#[derive(Default)]
pub(super) struct Form {
    agent: SelectState,
    account: SelectState,
    model: SelectState,
    typed: TextEdit,
    /// The stored model that `typed` started from.
    from: String,
    problem: Option<&'static str>,
}

/// Follow stored values without throwing away a model being typed.
pub(super) fn sync(app: &mut App) {
    let now = effective(app)
        .and_then(|p| p.default_model)
        .unwrap_or_default();
    let form = &mut app.features.accounts.general;
    // Replacing an unchanged field would drop its caret.
    if form.typed.text == form.from && form.from != now {
        form.typed = TextEdit::new(now.clone());
        form.problem = None;
    }
    form.from = now;
}

/// The server's rule: a short name without spaces.
fn check_model(model: &str) -> Option<&'static str> {
    if model.len() > 128 {
        Some("Use 128 characters or fewer.")
    } else if model.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Some("A model name can’t contain spaces.")
    } else {
        None
    }
}

fn set(key: &str, value: Option<&str>) -> (String, Option<String>) {
    (key.into(), value.map(Into::into))
}

/// Choose an agent. An account or model for another agent goes first, so no
/// computer ever sees a pair that can't work.
fn choose_agent(app: &mut App, agent: Option<&str>) {
    let Some(now) = effective(app) else { return };
    if now.default_agent.as_deref() == agent {
        return;
    }
    let mut changes = vec![];
    if now.default_account_id.is_some() {
        changes.push(set("defaultAccountId", None));
    }
    if now.default_model.is_some() {
        changes.push(set("defaultModel", None));
    }
    changes.push(set("defaultAgent", agent));
    change(app, changes);
    reset_model(app);
}

/// A model belongs to its agent, so a half-typed one goes with it.
fn reset_model(app: &mut App) {
    let form = &mut app.features.accounts.general;
    form.typed = TextEdit::new(String::new());
    form.from = String::new();
    form.problem = None;
}

fn save_model(app: &mut App) {
    let form = &mut app.features.accounts.general;
    let model = form.typed.text.trim().to_owned();
    form.problem = check_model(&model);
    if form.problem.is_some() {
        return;
    }
    form.typed = TextEdit::new(model.clone());
    change(
        app,
        [set(
            "defaultModel",
            (!model.is_empty()).then_some(model.as_str()),
        )],
    );
}

/// What stops the stored defaults from working together, if anything.
fn mismatch<'a>(preferences: &Preferences, accounts: &'a [Entry]) -> Option<(String, Fix<'a>)> {
    let id = preferences.default_account_id.as_deref();
    let account = id.and_then(|id| accounts.iter().find(|a| a.account_id == id));
    match (&preferences.default_agent, id, account) {
        (_, None, _) => None,
        (_, Some(_), None) => Some((
            "The default account no longer exists.".into(),
            Fix::ClearAccount,
        )),
        (None, _, Some(account)) => Some((
            format!("“{}” is set without an agent.", ui::visible(&account.name)),
            Fix::UseAgent(&account.agent),
        )),
        (Some(agent), _, Some(account)) if *agent != account.agent => Some((
            format!(
                "“{}” is for {}, not {}.",
                ui::visible(&account.name),
                agent_name(&account.agent),
                agent_name(agent)
            ),
            Fix::ClearAccount,
        )),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fix<'a> {
    ClearAccount,
    UseAgent(&'a str),
}

pub(super) fn view(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    if !super::sees_accounts(app) {
        return ui::empty(
            k,
            "Shared settings aren’t available",
            "This connection is limited to some projects. Connect with full access to see them.",
        );
    }
    let state = &app.features.accounts;
    let Some(preferences) = effective(app) else {
        return match &state.preferences.failure {
            Some(failure) => col()
                .w_full()
                .gap(12.0)
                .child(ui::failure(k, failure))
                .child(row().key("general-retry-row").child(ui::button(
                    k,
                    "general-retry",
                    "Try again",
                    ButtonVariant::Neutral,
                    true,
                    |app, _| {
                        app.pass("general-retry", "settings-tab-General");
                        super::refresh(app, &Hint::Everything);
                    },
                ))),
            None => ui::loading(k, "Loading settings"),
        };
    };
    let allowed = app.allows(PREFERENCES_SET, None);
    let mut page = col().key("general").w_full().gap(16.0);
    if !allowed {
        page = page.child(
            ui::note(
                k,
                "This connection can show these settings but not change them.",
            )
            .key("restricted"),
        );
    }
    let read = state.preferences.failure.as_ref();
    let read = read.filter(|failure| !app.bannered(failure));
    for failure in state.changes.failure.as_ref().into_iter().chain(read) {
        page = page.child(ui::failure(k, failure).key(format!("failure-{failure}")));
    }
    page.child(theme(k, &preferences, allowed).key("theme-card"))
        .child(defaults(app, k, &preferences, allowed, layer).key("defaults"))
        .child(
            ui::card(k)
                .child(ui::heading(
                    k,
                    "Shortcuts",
                    "Press a shortcut, then type the new keys. Backspace restores the default.",
                ))
                .child(shortcuts::view(app, k, &preferences.shortcuts))
                .key("shortcuts"),
        )
}

fn theme(k: &Kit, preferences: &Preferences, allowed: bool) -> El {
    let selected = THEMES.iter().position(|(id, _)| *id == preferences.theme);
    let mut card = ui::card(k)
        .child(ui::heading(
            k,
            "Theme",
            "Shared with your other Lil Code apps.",
        ))
        .child(
            SegmentedControl::new(&THEMES.map(|(_, name)| name), selected)
                .label("Theme")
                .aria_disabled(!allowed)
                .on_pick(move |app: &mut App, index: usize, _: &mut Tx| {
                    if allowed {
                        change(app, [set("theme", Some(THEMES[index].0))]);
                    }
                })
                .build(k)
                .key("theme"),
        );
    if selected.is_none() {
        card = card.child(ui::note(
            k,
            &format!(
                "Another app chose “{}”, which this one doesn’t have. It follows the system instead.",
                preferences.theme
            ),
        ).key("theme-unknown"));
    }
    card
}

fn defaults(
    app: &App,
    k: &Kit,
    preferences: &Preferences,
    allowed: bool,
    layer: &mut Vec<El>,
) -> El {
    let state = &app.features.accounts;
    let agent = preferences.default_agent.as_deref();
    let mut card = ui::card(k).child(ui::heading(
        k,
        "New conversations",
        "What to start with. You can choose something else each time.",
    ));
    // An account that isn't listed is gone only once the list was read.
    let listed = state.accounts.loaded;
    if !listed && let Some(failure) = &state.accounts.failure {
        card = card
            .child(ui::failure(k, failure).key("accounts-failure"))
            .child(row().key("accounts-again").child(ui::button(
                k,
                "accounts-retry",
                "Load accounts again",
                ButtonVariant::Neutral,
                true,
                |app, _| {
                    app.pass("accounts-retry", "settings-tab-General");
                    super::load_accounts(app);
                },
            )));
    }
    if let Some((words, fix)) = mismatch(preferences, &state.entries).filter(|_| listed) {
        let (label, changes) = match fix {
            Fix::ClearAccount => (
                "Clear the account".to_owned(),
                vec![set("defaultAccountId", None)],
            ),
            Fix::UseAgent(agent) => (
                format!("Use {}", agent_name(agent)),
                vec![set("defaultAgent", Some(agent))],
            ),
        };
        card = card.child(
            Callout::warning()
                .wrap_anywhere()
                .says("These defaults don’t work together", words)
                .child(row().key("fix-defaults-row").child(ui::button(
                    k,
                    "fix-defaults",
                    &label,
                    ButtonVariant::Neutral,
                    allowed,
                    move |app, _| {
                        app.pass("fix-defaults", "settings-tab-General");
                        change(app, changes.clone());
                    },
                )))
                .build(k)
                .role("status")
                .key("defaults-mismatch"),
        );
    }

    let mut agents = vec![SelectOption::new("", "No default")];
    for item in &app.shared.agents {
        let option = SelectOption::new(&item.agent, agent_name(&item.agent));
        agents.push(if item.available {
            option
        } else {
            option.detail("Not set up here")
        });
    }
    if let Some(agent) = agent.filter(|id| app.shared.agents.iter().all(|a| a.agent != **id)) {
        agents.push(SelectOption::new(agent, agent_name(agent)).detail("Not offered here"));
    }
    card = card.child(
        ui::field(
            k,
            "Agent",
            Choices::options("default-agent", agents)
                .current(Some(agent.unwrap_or_default()))
                .open_state(&state.general.agent, |app: &mut App| {
                    &mut app.features.accounts.general.agent
                })
                .appearance(SelectAppearance::Field)
                .fill()
                .label("Default agent")
                .disabled(!allowed)
                .on_choose(|app: &mut App, id: &str, _: &mut Tx| {
                    choose_agent(app, (!id.is_empty()).then_some(id));
                })
                .build(k, layer),
        )
        .key("agent"),
    );

    let Some(agent) = agent else {
        return card.child(ui::note(
            k,
            "Choose an agent to also set an account and a model.",
        ));
    };
    let account_id = preferences.default_account_id.as_deref();
    let fitting: Vec<_> = state.entries.iter().filter(|a| a.agent == agent).collect();
    let account = fitting
        .iter()
        .find(|entry| Some(entry.account_id.as_str()) == account_id)
        .copied();
    let needs = app
        .shared
        .agents
        .iter()
        .any(|item| item.agent == agent && item.requires_account);
    if listed && (needs || !fitting.is_empty()) {
        let mut options = vec![SelectOption::new("", "No default")];
        options.extend(fitting.iter().map(|entry| {
            SelectOption::new(&entry.account_id, ui::visible(&entry.name)).detail(
                match &entry.auth {
                    lil_rune_core::model::Open::Known(auth) => super::billing(*auth),
                    lil_rune_core::model::Open::Unknown(name) => {
                        format!("Unknown ({})", ui::visible(name))
                    }
                },
            )
        }));
        card = card.child(
            ui::field(
                k,
                "Account",
                Choices::options("default-account", options)
                    .current(Some(account.map_or("", |entry| entry.account_id.as_str())))
                    .open_state(&state.general.account, |app: &mut App| {
                        &mut app.features.accounts.general.account
                    })
                    .appearance(SelectAppearance::Field)
                    .fill()
                    .label("Default account")
                    .disabled(!allowed)
                    .on_choose(|app: &mut App, id: &str, _: &mut Tx| {
                        change(
                            app,
                            [set("defaultAccountId", (!id.is_empty()).then_some(id))],
                        );
                    })
                    .build(k, layer),
            )
            .key("account"),
        );
    }
    if !listed {
        // Nothing to say about accounts yet.
    } else if fitting.is_empty() && needs {
        card = card.child(
            ui::note(
                k,
                &format!(
                    "{} needs an account. Add one in Accounts.",
                    agent_name(agent)
                ),
            )
            .key("account-needed"),
        );
    } else if account.is_none() && needs {
        card = card.child(
            ui::note(
                k,
                "Without an account here, you choose one for each conversation.",
            )
            .key("account-none"),
        );
    }
    if account.is_some_and(|entry| entry.is(AccountAuth::ApiKey)) {
        card = card.child(ui::note(
            k,
            "This account uses an API key, which can bill separately. The server won’t use it on its own, so you still pick it for each conversation.",
        ).key("account-key"));
    }
    if agent == "fake" {
        return card;
    }
    card.child(
        model(
            app,
            k,
            agent,
            account,
            preferences.default_model.as_deref(),
            allowed,
            layer,
        )
        .key("model"),
    )
}

fn model(
    app: &App,
    k: &Kit,
    agent: &str,
    account: Option<&Entry>,
    current: Option<&str>,
    allowed: bool,
    layer: &mut Vec<El>,
) -> El {
    let state = &app.features.accounts;
    let account_id = account.map(|entry| entry.account_id.as_str());
    let known = state.models(agent, account_id);
    let mut body = col().w_full().gap(8.0);
    if known.is_empty() {
        let form = &state.general;
        let changed = form.typed.text.trim() != current.unwrap_or_default();
        let input = TextInput::new(&form.typed)
            .label("Default model")
            .placeholder(if agent == "opencode" {
                "openai/model-name"
            } else {
                "The agent decides"
            })
            .width(None)
            .invalid(form.problem.is_some())
            .disabled(!allowed)
            .on_edit(|app: &mut App| &mut app.features.accounts.general.typed)
            .on_submit(|app: &mut App, _: &mut Tx| save_model(app))
            .build(k);
        let input = match form.problem {
            Some(words) => input.append_control_description(words),
            None => input,
        };
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(input.grow(1.0).shrink().min_w(0.0))
                .child(
                    ui::button(
                        k,
                        "save-model",
                        "Save",
                        ButtonVariant::Neutral,
                        allowed && changed,
                        |app, _| save_model(app),
                    )
                    .label("Save default model"),
                )
                .key("typed"),
        );
        if let Some(problem) = form.problem {
            body = body.child(ui::note(k, problem).role("alert").key("problem"));
        }
        if changed {
            body = body.child(ui::note(k, "Not saved yet.").key("unsaved"));
        }
        body = body
            .child(ui::note(
                k,
                "Leave it empty to let the agent decide. Checking lists the models it reports.",
            ))
            .child(row().child(check(app, k, agent, account)));
    } else {
        let mut options = vec![SelectOption::new("", "The agent decides")];
        options.extend(known.iter().map(|model| {
            let option = SelectOption::new(&model.id, &model.id);
            if model.default == Some(true) {
                option.detail("Agent’s default")
            } else {
                option
            }
        }));
        if let Some(current) = current.filter(|id| known.iter().all(|model| model.id != **id)) {
            options.push(SelectOption::new(current, current).detail("Not in this account’s list"));
        }
        body = body.child(
            Choices::options("default-model", options)
                .current(Some(current.unwrap_or_default()))
                .open_state(&state.general.model, |app: &mut App| {
                    &mut app.features.accounts.general.model
                })
                .appearance(SelectAppearance::Field)
                .fill()
                .label("Default model")
                .disabled(!allowed)
                .on_choose(|app: &mut App, id: &str, _: &mut Tx| {
                    change(app, [set("defaultModel", (!id.is_empty()).then_some(id))]);
                })
                .build(k, layer),
        );
    }
    // A failed or empty check explains why there's still no list.
    if known.is_empty() {
        body =
            body.children(agents::result(app, k, agent, account).map(|el| el.key("check-result")));
    }
    ui::field(k, "Model", body)
}

fn check(app: &App, k: &Kit, agent: &str, account: Option<&Entry>) -> El {
    let id = account.map(|entry| entry.account_id.clone());
    let busy = app.features.accounts.inspecting(agent, id.as_deref());
    let agent = agent.to_owned();
    ui::button(
        k,
        "check-models",
        if busy { "Checking…" } else { "Check models" },
        ButtonVariant::Ghost,
        !busy && app.allows(AGENT_INSPECT, None),
        move |app, _| inspect(app, &agent, id.as_deref(), false),
    )
}

#[cfg(test)]
impl Form {
    pub(super) fn typed(&self) -> &str {
        &self.typed.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_rune_core::model;
    use serde_json::json;

    fn stored(agent: Option<&str>, account: Option<&str>) -> Preferences {
        Preferences {
            theme: "system".into(),
            default_agent: agent.map(Into::into),
            default_model: None,
            default_account_id: account.map(Into::into),
            shortcuts: Default::default(),
        }
    }

    #[test]
    fn stored_defaults_that_cannot_work_get_a_fix() {
        let accounts: Vec<Entry> = vec![
            model::read(&json!({
                "accountId": "a", "name": "Work", "agent": "codex", "provider": "openai",
                "auth": "subscription", "credentialStatus": "localLogin"
            }))
            .unwrap(),
        ];
        let fix = |agent, account| mismatch(&stored(agent, account), &accounts).map(|m| m.1);
        assert_eq!(fix(Some("codex"), Some("a")), None);
        assert_eq!(fix(Some("codex"), None), None);
        assert_eq!(fix(Some("claude"), Some("a")), Some(Fix::ClearAccount));
        assert_eq!(fix(Some("codex"), Some("gone")), Some(Fix::ClearAccount));
        assert_eq!(fix(None, Some("a")), Some(Fix::UseAgent("codex")));
    }

    #[test]
    fn a_model_name_follows_the_servers_rule() {
        assert!(check_model("openai/gpt-5").is_none() && check_model("").is_none());
        assert!(check_model("gpt 5").is_some());
        assert!(check_model(&"x".repeat(129)).is_some());
    }
}
