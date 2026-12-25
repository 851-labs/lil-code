use super::*;
use crate::{Section, testing::Ui};
use lil_rune_core::{
    connect_direct,
    testing::{LossyProxy, Server, binary},
};
use rune::{KeyEvent, Mods, PhysicalInput, PhysicalKeyCode};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use zeroize::Zeroizing;

/// Never a real key. Long enough that finding it anywhere is a leak.
const SECRET: &str = "sk-test-only-3f9c1d7a5b2e8064";
const BILLING: &str =
    "Using this key can cost money. It’s billed separately from any ChatGPT subscription.";
const SHARING: &str =
    "Share this key with all my paired computers, now and later, so Codex works there too.";
const LINK: &str = "http://127.0.0.1:1455/login/4b0b7a52-6f0f-4d3e-9d0a-2f1c3e5a7b9d";

fn settings(ui: &mut Ui, section: Section) {
    ui.act(move |app| app.go(Route::Settings(section)));
}

/// The accounts screen of a fresh server.
fn accounts() -> Ui {
    accounts_on(Server::start())
}

fn accounts_on(server: Server) -> Ui {
    let mut ui = Ui::with(server, |server| Box::pin(server.owner()));
    settings(&mut ui, Section::Accounts);
    ui.until_shown("button", "Check Codex");
    ui
}

/// The general screen, once everything is loaded.
fn general_on(mut ui: Ui) -> Ui {
    settings(&mut ui, Section::General);
    ui.until("preferences", |app| app.shared.preferences.is_some());
    ui.until("agents", |app| !app.shared.agents.is_empty());
    ui
}

fn save(ui: &Ui, agent: &str, auth: &str, name: &str) -> String {
    let input = json!({"requestId": fresh_id(), "agent": agent, "auth": auth, "name": name});
    ui.call("account.save", input)["accountId"]
        .as_str()
        .unwrap()
        .into()
}

fn set(ui: &Ui, key: &str, value: Value) {
    ui.call(
        "preferences.set",
        json!({"requestId": fresh_id(), "key": key, "value": value}),
    );
}

fn choose(ui: &mut Ui, select: &str, option: &str) {
    ui.press("combobox", select);
    ui.press("option", option);
}

/// Scroll to a control below the fold, then press it.
fn reach(ui: &mut Ui, key: &str, name: &str) {
    ui.until_shown("button", name);
    // What loads above it would move it again.
    ui.until("the agents", |app| !app.shared.agents.is_empty());
    bring(ui, key);
    ui.press("button", name);
}

fn bring(ui: &mut Ui, key: &str) {
    let action = rune::a11y::Action::ScrollIntoView;
    assert!(ui.rt().accessibility_action(key, action, None));
    for _ in 0..60 {
        ui.rt().frame(1.0 / 60.0);
    }
}

/// Rune leaves secure fields out of role queries, so this one goes by key.
fn type_key(ui: &mut Ui, words: &str) {
    assert!(ui.tree().contains("password-input"), "the field is secure");
    ui.rt()
        .update(|_, tx| tx.focus_in("account-key", "input", false));
    ui.settle();
    ui.rt().paste(words);
    ui.settle();
}

/// The shell's own dialog and notices have a 20 point close button.
#[track_caller]
fn audit_beside_shell(ui: &mut Ui) {
    let issues = ui.rt().a11y_audit();
    let mine: Vec<_> = issues
        .iter()
        .filter(|issue| issue.key.as_deref() != Some("close"))
        .collect();
    assert!(mine.is_empty(), "{mine:#?}");
}

fn attempts(ui: &mut Ui, method: &str) -> usize {
    let api = ui.app().api.clone().unwrap();
    api.log().iter().filter(|c| c.method == method).count()
}

/// Every file below a folder, to look for things that must not be there.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => found.extend(files(&entry.path())),
            Ok(kind) if kind.is_file() => found.push(entry.path()),
            _ => {}
        }
    }
    found
}

/// The secret is not drawn, announced, logged or saved.
#[track_caller]
fn no_trace(ui: &mut Ui, secret: &str) {
    assert!(!ui.tree().contains(secret), "in the accessibility tree");
    let app = ui.app();
    assert!(app.notices.iter().all(|n| !n.text.contains(secret)));
    assert!(
        app.unresolved
            .iter()
            .all(|u| !u.item.label.contains(secret))
    );
    let log = format!("{:?}", app.api.as_ref().map(|api| api.log()));
    assert!(!log.contains(secret), "in the log");
    let mut seen = 0;
    for file in files(ui.server.dir.path()) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        seen += 1;
        assert!(
            !bytes
                .windows(secret.len())
                .any(|part| part == secret.as_bytes()),
            "in {}",
            file.display()
        );
    }
    assert!(seen > 0, "nothing was searched");
}

#[test]
fn a_subscription_account_is_added_connected_renamed_and_removed() {
    let mut ui = accounts();
    ui.until_shown("button", "Add account");
    ui.audit();
    ui.snap("accounts-empty");
    ui.press("button", "Add account");
    ui.audit();
    ui.snap("accounts-add-subscription");
    ui.press("button", "Add");
    assert!(ui.tree().contains("Enter a name."));
    assert_eq!(attempts(&mut ui, "account.save"), 0);
    ui.fill("Name", "Work");
    ui.press("button", "Add");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    assert!(!ui.app().features.accounts.form.open());
    assert!(ui.tree().contains("Not connected here"));

    ui.press("button", "Use this computer’s sign-in for Work");
    ui.until_shown("button", "Disconnect Work");
    ui.audit();
    ui.snap("accounts-connected");
    let id = ui.app().shared.accounts[0].account_id.clone();
    let status = |ui: &Ui| ui.call("account.list", json!({}))["accounts"][0].clone();
    assert_eq!(status(&ui)["credentialStatus"], "localLogin");

    // Only one account can use this computer's sign-in.
    save(&ui, "codex", "subscription", "Second");
    ui.press("button", "Use this computer’s sign-in for Second");
    ui.until("the refusal", |app| {
        app.features
            .accounts
            .failures
            .values()
            .any(|f| f.is("login_in_use"))
    });
    assert!(ui.tree().contains("Another account already uses"));

    ui.press("button", "Disconnect Work");
    ui.until_shown("button", "Use this computer’s sign-in for Work");
    ui.press("button", "Rename Work");
    ui.fill("Name", "Side projects");
    ui.press("button", "Rename");
    ui.until("the new name", |app| {
        app.shared
            .accounts
            .iter()
            .any(|a| a.name.contains("Side projects"))
    });

    set(&ui, "defaultAgent", json!("codex"));
    set(&ui, "defaultAccountId", json!(id));
    ui.until("the default", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.default_account_id.is_some())
    });
    let name = ui
        .app()
        .features
        .accounts
        .entry(&id)
        .map(|entry| entry.name.clone())
        .unwrap();
    ui.press("button", &format!("Remove {name}"));
    let tree = ui.tree();
    for words in [
        "can’t continue",
        "lose their default account",
        "stays signed in",
        "can’t be undone",
    ] {
        assert!(tree.contains(words), "{words}");
    }
    audit_beside_shell(&mut ui);
    ui.snap("accounts-remove");
    assert_eq!(attempts(&mut ui, "account.remove"), 0);
    ui.press("button", "Remove account");
    ui.until("removal", |app| app.shared.accounts.len() == 1);
    // Its row is gone, so the keyboard is on something that stays.
    assert_eq!(ui.focused(), "Add account");
    ui.until("the default to clear", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.default_account_id.is_none())
    });
    for method in [
        "account.save",
        "account.bind",
        "account.remove",
        "account.list",
    ] {
        assert!(ui.sent(method), "{method}");
    }
}

#[test]
fn a_key_needs_consent_and_leaves_no_trace() {
    let mut ui = accounts();
    ui.press("button", "Add account");
    ui.press("radio", "API key");
    ui.fill("Name", "Metered");
    type_key(&mut ui, SECRET);
    no_trace(&mut ui, SECRET);
    // Nothing goes out without both kinds of consent.
    ui.act(form::submit_for_test);
    assert_eq!(attempts(&mut ui, "account.save"), 0);
    ui.press("checkbox", BILLING);
    ui.act(form::submit_for_test);
    assert_eq!(attempts(&mut ui, "account.save"), 0);
    ui.press("checkbox", SHARING);
    ui.audit();
    ui.snap("accounts-add-key");
    ui.press("button", "Add");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    assert!(ui.sent("account.save"));
    assert!(ui.app().features.accounts.form.key_is_empty());
    let saved = ui.call("account.list", json!({}));
    assert_eq!(saved["accounts"][0]["credentialStatus"], "apiKey");
    assert_eq!(saved["accounts"][0]["auth"], "apiKey");
    no_trace(&mut ui, SECRET);

    // Replacing it asks for consent again.
    ui.press("button", "Replace key for Metered");
    ui.audit();
    ui.snap("accounts-replace-key");
    let other = "sk-test-only-replacement-77aa";
    type_key(&mut ui, other);
    ui.act(form::submit_for_test);
    assert_eq!(attempts(&mut ui, "account.save"), 1);
    ui.press("checkbox", BILLING);
    ui.press("checkbox", SHARING);
    ui.press("button", "Save key");
    ui.until("the form to close", |app| {
        !app.features.accounts.form.open()
    });
    assert_eq!(attempts(&mut ui, "account.save"), 2);
    no_trace(&mut ui, other);

    // Removing the key keeps the account.
    ui.press("button", "Remove key for Metered");
    assert!(ui.tree().contains("every paired computer"));
    ui.press("button", "Remove key");
    ui.until_shown("button", "Add key for Metered");
    assert_eq!(ui.app().shared.accounts.len(), 1);
}

#[test]
fn a_refused_key_must_be_typed_again_and_an_abandoned_one_is_wiped() {
    let mut ui = accounts();
    save(&ui, "codex", "apiKey", "Taken");
    ui.until("the first account", |app| app.shared.accounts.len() == 1);
    let fill = |ui: &mut Ui, key: &str| {
        ui.press("button", "Add account");
        ui.press("radio", "API key");
        ui.fill("Name", "Taken");
        type_key(ui, key);
        ui.act(form::consent_for_test);
    };
    // A typo is caught here, so the key stays to be fixed.
    fill(&mut ui, "has a space");
    ui.press("button", "Add");
    assert!(ui.tree().contains("can’t contain spaces"));
    assert_eq!(attempts(&mut ui, "account.save"), 0);
    assert!(!ui.app().features.accounts.form.key_is_empty());
    ui.press("button", "Cancel");
    assert!(ui.app().features.accounts.form.key_is_empty());

    fill(&mut ui, SECRET);
    ui.press("button", "Add");
    ui.until("the refusal", |app| app.features.accounts.form.refused());
    assert!(ui.app().features.accounts.form.key_is_empty());
    assert!(ui.tree().contains("Enter it again"));
    ui.snap("accounts-key-refused");
    no_trace(&mut ui, SECRET);
    ui.press("button", "Cancel");

    fill(&mut ui, SECRET);
    settings(&mut ui, Section::General);
    assert!(ui.app().features.accounts.form.key_is_empty());
    assert!(!ui.app().features.accounts.form.open());
    no_trace(&mut ui, SECRET);

    settings(&mut ui, Section::Accounts);
    fill(&mut ui, SECRET);
    ui.act(App::disconnect);
    assert!(ui.app().features.accounts.form.key_is_empty());
    no_trace(&mut ui, SECRET);
}

#[test]
fn a_key_whose_reply_was_lost_is_never_saved_to_disk() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    settings(&mut ui, Section::Accounts);
    ui.until_shown("button", "Check Codex");
    ui.press("button", "Add account");
    ui.press("radio", "API key");
    ui.fill("Name", "Metered");
    type_key(&mut ui, SECRET);
    ui.act(form::consent_for_test);
    proxy.lose_replies(true);
    ui.press("button", "Add");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    assert!(!ui.app().features.accounts.form.open());
    assert!(ui.app().features.accounts.form.key_is_empty());
    no_trace(&mut ui, SECRET);
    proxy.lose_replies(false);
    ui.press("button", "Retry same request");
    ui.until("the receipt", |app| app.unresolved.is_empty());
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    no_trace(&mut ui, SECRET);
}

#[test]
fn a_late_reply_leaves_another_form_alone() {
    let mut ui = accounts();
    settings(&mut ui, Section::Accounts);
    ui.until_shown("button", "Check Codex");
    ui.press("button", "Add account");
    ui.press("radio", "Subscription");
    ui.fill("Name", "First");
    // Close it and open another before the reply can arrive.
    ui.act(form::submit_and_open_another);
    ui.fill("Name", "Second");
    ui.until("the first account", |app| app.shared.accounts.len() == 1);
    assert!(ui.app().features.accounts.form.open());
    assert!(ui.shows("textbox", "Name"));
    ui.press("radio", "Subscription");
    ui.press("button", "Add");
    ui.until("both accounts", |app| app.shared.accounts.len() == 2);

    // A refusal of a form that's gone still reaches the person.
    ui.press("button", "Add account");
    ui.press("radio", "Subscription");
    ui.fill("Name", "First");
    ui.act(form::submit_and_open_another);
    ui.until("the refusal", |app| {
        let mut all = app.notices.iter();
        all.any(|n| n.text.starts_with("The account wasn’t saved."))
    });
    assert!(ui.app().features.accounts.form.open());
    assert!(!ui.tree().contains("already has an account"));
}

#[test]
fn a_retried_sign_in_goes_on() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    settings(&mut ui, Section::Accounts);
    save(&ui, "codex", "subscription", "Work");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let _host = pair(&mut ui);
    proxy.lose_replies(true);
    reach(&mut ui, "login-start", "Start sign-in");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    assert!(ui.app().features.accounts.login.session.is_none());
    ui.press("button", "Retry same request");
    ui.until("the sign-in", |app| {
        app.features.accounts.login.session.is_some()
    });
    assert!(ui.app().unresolved.is_empty());
}

#[test]
fn unfamiliar_accounts_are_shown_but_not_changed() {
    let mut ui = accounts();
    ui.hold();
    ui.act(|app| {
        show_accounts(
            app,
            &[
                json!({"accountId": "a", "name": "From the future", "agent": "newagent",
                    "provider": "somewhere", "auth": "passkey", "credentialStatus": "asleep"}),
                json!({"accountId": "b", "name": "Odd state", "agent": "codex",
                    "provider": "openai", "auth": "subscription", "credentialStatus": "asleep"}),
                json!({"name": "No ID"}),
            ],
        );
        app.shared.agents.push(Agent {
            agent: "newagent".into(),
            available: true,
            requires_account: true,
        });
    });
    let tree = ui.tree();
    for words in [
        "Unknown (asleep)",
        "Unknown sign-in (passkey)",
        "1 more can’t be shown",
        "doesn’t know this agent",
    ] {
        assert!(tree.contains(words), "{words}");
    }
    assert!(ui.shows("button", "Remove From the future"));
    assert!(!ui.shows("button", "Rename From the future"));
    assert!(ui.shows("button", "Rename Odd state"));
    // Other features only get accounts they can trust.
    assert!(ui.app().shared.accounts.is_empty());
    ui.audit();
    ui.snap("accounts-unknown");
}

#[test]
fn preferences_are_changed_reset_and_followed_from_elsewhere() {
    let mut ui = general_on(Ui::start());
    ui.audit();
    ui.snap("general-empty");
    ui.press("radio", "Dark");
    ui.until("dark", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.theme == "dark")
    });
    assert!(ui.sent("preferences.set") && ui.sent("preferences.read"));
    assert_eq!(ui.call("preferences.read", json!({}))["theme"], "dark");

    // Another app changes things.
    let codex = save(&ui, "codex", "subscription", "Work");
    let claude = save(&ui, "claude", "subscription", "Writing");
    set(&ui, "theme", json!("light"));
    ui.until("light", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.theme == "light")
    });
    ui.until("both accounts", |app| app.shared.accounts.len() == 2);

    // Only accounts for the chosen agent are offered.
    choose(&mut ui, "Default agent", "Codex");
    ui.press("combobox", "Default account");
    assert!(ui.shows("option", "Work") && !ui.shows("option", "Writing"));
    ui.press("option", "Work");
    ui.fill("Default model", "gpt-5");
    ui.press("button", "Save default model");
    ui.until("the defaults", |app| {
        app.features.accounts.changes.queue.is_empty()
            && app.shared.preferences.as_ref().is_some_and(|p| {
                p.default_agent.as_deref() == Some("codex")
                    && p.default_account_id.is_some()
                    && p.default_model.as_deref() == Some("gpt-5")
            })
    });
    assert_eq!(
        ui.call("preferences.read", json!({}))["defaultAccountId"],
        codex.as_str()
    );
    ui.audit();
    ui.snap("general-defaults");

    // Another agent can't keep this account or model.
    choose(&mut ui, "Default agent", "Claude Code");
    ui.until("the switch", |app| {
        app.features.accounts.changes.queue.is_empty()
    });
    let now = ui.call("preferences.read", json!({}));
    assert_eq!(now["defaultAgent"], "claude");
    assert!(now["defaultAccountId"].is_null() && now["defaultModel"].is_null());

    // Another app can still leave a pair that doesn't work.
    set(&ui, "defaultAccountId", json!(claude));
    set(&ui, "defaultAgent", json!("codex"));
    ui.until_shown("button", "Clear the account");
    assert!(
        ui.tree()
            .contains("“Writing” is for Claude Code, not Codex.")
    );
    ui.audit();
    ui.snap("general-mismatch");
    ui.press("button", "Clear the account");
    ui.until("the fix", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.default_account_id.is_none())
    });

    choose(&mut ui, "Default agent", "No default");
    ui.until("the reset", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.default_agent.is_none())
    });
    assert!(ui.call("preferences.read", json!({}))["defaultAgent"].is_null());
}

#[test]
fn a_model_being_typed_survives_changes_from_elsewhere_and_failures() {
    let mut ui = general_on(Ui::start());
    choose(&mut ui, "Default agent", "Codex");
    ui.until("the agent", |app| {
        app.features.accounts.changes.queue.is_empty()
    });
    ui.fill("Default model", "two words");
    ui.press("button", "Save default model");
    assert!(ui.tree().contains("can’t contain spaces"));
    set(&ui, "defaultModel", json!("other"));
    ui.until("the other model", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.default_model.is_some())
    });
    assert_eq!(ui.app().features.accounts.general.typed(), "two words");

    ui.server.stop();
    ui.until("the stream to drop", |app| !app.live);
    ui.press("radio", "Light");
    ui.until("the failure", |app| {
        app.features.accounts.changes.failure.is_some()
    });
    assert!(ui.tree().contains("Can’t reach the server"));
    assert_eq!(
        ui.app().shared.preferences.as_ref().unwrap().theme,
        "system"
    );
    assert_eq!(ui.app().features.accounts.general.typed(), "two words");
}

fn chord(ui: &mut Ui, key: PhysicalKeyCode, mods: Mods) {
    for pressed in [true, false] {
        ui.rt().physical_input(PhysicalInput::Key {
            key,
            mods,
            pressed,
            repeat: false,
            text: None,
            consumed_mods: Mods::default(),
        });
        ui.settle();
    }
}

#[test]
fn shortcuts_are_recorded_refused_reset_and_followed() {
    let mut ui = general_on(Ui::start());
    let command = Mods {
        cmd: true,
        logo: true,
        ..Mods::default()
    };
    ui.press("button", "Shortcut: New conversation");
    chord(&mut ui, PhysicalKeyCode::Comma, command);
    assert!(
        ui.tree().contains("already used for “Open settings”"),
        "{}",
        ui.tree()
    );
    ui.snap("general-shortcut-conflict");
    assert_eq!(attempts(&mut ui, "preferences.set"), 0);

    chord(&mut ui, PhysicalKeyCode::Escape, Mods::default());
    ui.press("button", "Shortcut: New conversation");
    chord(&mut ui, PhysicalKeyCode::KeyJ, command);
    ui.until("the shortcut", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| !p.shortcuts.is_empty())
    });
    let stored = ui.call("preferences.read", json!({}));
    assert_eq!(stored["shortcuts"]["newThread"], "cmd+j");
    let press = |c| KeyEvent {
        key: rune::Key::Command(c),
        mods: command,
    };
    assert_eq!(
        super::command(ui.app(), &press('j')),
        Some(Action::NewThread)
    );
    assert_eq!(super::command(ui.app(), &press('n')), None);
    assert_eq!(
        super::command(ui.app(), &press(',')),
        Some(Action::Settings)
    );

    // The window itself obeys them.
    let hit = |ui: &mut Ui, c| {
        ui.rt().update(move |app, tx| {
            let on_key = crate::shell::spec().on_key.unwrap();
            on_key(app, &press(c), tx);
        });
        ui.settle();
    };
    hit(&mut ui, 'n');
    assert_eq!(ui.app().route, Route::Settings(Section::General));
    hit(&mut ui, 'j');
    assert_eq!(ui.app().route, Route::New);
    hit(&mut ui, ',');
    assert_eq!(ui.app().route, Route::Settings(Section::General));

    ui.press("button", "Reset New conversation");
    ui.until("the reset", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.shortcuts.is_empty())
    });
    assert_eq!(
        super::command(ui.app(), &press('n')),
        Some(Action::NewThread)
    );

    // Another app's choices: a clash, an unknown action and nonsense.
    set(&ui, "shortcut.settings", json!("Command-N"));
    set(&ui, "shortcut.send", json!("Command-Return"));
    set(&ui, "shortcut.sidebar", json!("the red button"));
    ui.until("three shortcuts", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.shortcuts.len() == 3)
    });
    let tree = ui.tree();
    for words in [
        "does two things",
        "Other apps use these",
        "which this app can’t read",
    ] {
        assert!(tree.contains(words), "{words}");
    }
    ui.audit();
    ui.act(|app| app.go(Route::New));
    settings(&mut ui, Section::General);
    bring(&mut ui, "shortcut-reset-send");
    ui.snap("general-shortcuts-foreign");
}

#[test]
fn a_narrow_connection_sees_no_accounts_and_asks_for_nothing_it_lacks() {
    let mut ui = Ui::with(Server::start(), |server| {
        Box::pin(async move {
            let project = server.project("sample").await;
            server.scoped(&["read"], Some(&project)).await
        })
    });
    settings(&mut ui, Section::General);
    assert!(ui.tree().contains("limited to some projects"));
    ui.audit();
    ui.snap("general-narrow");
    settings(&mut ui, Section::Accounts);
    ui.until("agents", |app| !app.shared.agents.is_empty());
    assert!(ui.tree().contains("limited to some projects"));
    assert!(!ui.shows("button", "Add account"));
    ui.audit();
    ui.snap("accounts-narrow");
    for method in ["account.list", "preferences.read", "device.list"] {
        assert_eq!(attempts(&mut ui, method), 0, "{method}");
    }
}

#[test]
fn a_read_only_connection_shows_everything_and_changes_nothing() {
    let mut ui = Ui::with(Server::start(), |server| {
        Box::pin(async move {
            let input = json!({"requestId": fresh_id(), "agent": "codex",
                "auth": "subscription", "name": "Work"});
            server.call("account.save", input).await;
            server.scoped(&["read"], None).await
        })
    });
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    settings(&mut ui, Section::Accounts);
    for name in [
        "Add account",
        "Rename Work",
        "Remove Work",
        "Use this computer’s sign-in for Work",
        "Check Work",
    ] {
        ui.refuse("button", name);
    }
    settings(&mut ui, Section::General);
    assert!(ui.tree().contains("but not change them"));
    ui.refuse("radio", "Dark");
    ui.audit();
    assert!(ui.app().confirm.is_none() && !ui.app().features.accounts.form.open());
    for method in [
        "account.save",
        "account.bind",
        "account.remove",
        "preferences.set",
        "agent.inspect",
    ] {
        assert_eq!(attempts(&mut ui, method), 0, "{method}");
    }
}

/// A server with its own empty home folder, so provider programs can never
/// find the person's sign-in. Its provider is the server's own test peer.
struct Homed {
    child: Child,
    url: String,
    token: String,
}

impl Homed {
    fn start(dir: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let private = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let root = dir.canonicalize().unwrap().join("homed");
        let login = root.join("home/.codex");
        std::fs::create_dir_all(&login).unwrap();
        for path in [&root, &root.join("home"), &login] {
            private(path, 0o700);
        }
        std::fs::write(login.join("auth.json"), "{}").unwrap();
        private(&login.join("auth.json"), 0o600);
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../server/crates/cli/tests/inspect/peer.rs");
        let peer = root.join("cli");
        let built = Command::new("rustc")
            .args(["--edition=2024", "-o"])
            .args([&peer, &source])
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(built.success(), "build the stand-in provider");
        private(&peer, 0o700);
        let mut child = Command::new(binary().canonicalize().unwrap())
            .env_clear()
            .env("HOME", root.join("home"))
            .env("TMPDIR", &root)
            .args(["serve", "--passphrase-stdin", "--print-token", "--profile"])
            .arg(root.join("profile"))
            .arg("--provider-network")
            .arg("--codex")
            .arg(&peer)
            .arg("--claude")
            .arg(&peer)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"disposable test passphrase\n")
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap();
        Self {
            child,
            url: ready["url"].as_str().unwrap().into(),
            token: ready["token"].as_str().unwrap().into(),
        }
    }
}

impl Drop for Homed {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

#[test]
fn agents_are_checked_only_on_request_and_their_models_are_offered() {
    let server = Server::start();
    let homed = Homed::start(server.dir.path());
    let (url, token) = (homed.url.clone(), Zeroizing::new(homed.token.clone()));
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    settings(&mut ui, Section::Accounts);
    ui.until_shown("button", "Check Codex");
    settings(&mut ui, Section::General);
    settings(&mut ui, Section::Accounts);
    assert_eq!(attempts(&mut ui, "agent.inspect"), 0);

    ui.press("button", "Check Codex");
    ui.until("the check", |app| {
        app.features.accounts.inspection("codex", None).is_some()
    });
    assert!(ui.tree().contains("0.123.4"));
    assert!(ui.shows("status", "Check result: Installed"));

    ui.press("button", "Add account");
    ui.fill("Name", "Work");
    ui.press("button", "Add");
    ui.press("button", "Use this computer’s sign-in for Work");
    ui.until_shown("button", "Disconnect Work");
    ui.press("button", "Check Work");
    ui.until_shown("status", "Check result: Ready");
    let id = ui.app().shared.accounts[0].account_id.clone();
    let models = ui
        .app()
        .features
        .accounts
        .models("codex", Some(&id))
        .to_vec();
    assert_eq!(models[0].id, "gpt-5");
    assert_eq!(models[0].reasoning_efforts, ["low", "high"]);
    assert_eq!(models[0].default_reasoning_effort.as_deref(), Some("high"));
    assert!(!ui.tree().contains("% used"));
    ui.press("button", "Show limits for Work");
    ui.until("limits", |app| {
        app.features
            .accounts
            .inspection("codex", Some(&id))
            .is_some_and(|found| found.limits.len() == 2)
    });
    assert!(ui.tree().contains("5-hour limit"));
    assert!(!ui.tree().contains("forbidden-marker"));
    ui.audit();
    ui.snap("accounts-checked");

    // General offers those models for this account.
    settings(&mut ui, Section::General);
    choose(&mut ui, "Default agent", "Codex");
    choose(&mut ui, "Default account", "Work");
    ui.until_shown("combobox", "Default model");
    choose(&mut ui, "Default model", "o3");
    ui.until("the model", |app| {
        app.shared
            .preferences
            .as_ref()
            .is_some_and(|p| p.default_model.as_deref() == Some("o3"))
    });
    ui.audit();
    ui.snap("general-models");

    // A different sign-in state makes the old result meaningless.
    settings(&mut ui, Section::Accounts);
    ui.press("button", "Disconnect Work");
    let id = ui.app().shared.accounts[0].account_id.clone();
    ui.until("the result to go", |app| {
        app.features
            .accounts
            .inspection("codex", Some(&id))
            .is_none()
    });
    assert!(ui.sent("agent.inspect") && ui.sent("agent.list"));
}

/// Pair a second real server and return it.
fn pair(ui: &mut Ui) -> Server {
    let host = Server::start();
    let code = ui.call("device.invite", json!({"requestId": fresh_id()}))["code"].clone();
    ui.tokio.block_on(host.call(
        "device.join",
        json!({"requestId": fresh_id(), "code": code}),
    ));
    ui.act(login::load_devices);
    ui.until_shown("combobox", "Computer to sign in");
    host
}

#[test]
fn a_paired_computer_reports_why_it_cannot_sign_in() {
    let mut ui = accounts();
    ui.until_says("No other computers are paired");
    save(&ui, "codex", "subscription", "Work");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let mut host = pair(&mut ui);
    ui.audit();
    bring(&mut ui, "login-start");
    ui.snap("login-choose");
    reach(&mut ui, "login-start", "Start sign-in");
    ui.until_says("Sign-in: Didn’t work.");
    assert!(ui.sent("remote.login.start") && ui.sent("remote.login.read"));
    ui.audit();
    bring(&mut ui, "login-start");
    ui.snap("login-failed");

    host.stop();
    let before = attempts(&mut ui, "remote.login.start");
    reach(&mut ui, "login-start", "Start sign-in");
    ui.until("another start", |app| {
        let login = &app.features.accounts.login;
        let api = app.api.as_ref().unwrap();
        api.log()
            .iter()
            .filter(|c| c.method == "remote.login.start")
            .count()
            > before
            && !login.starting()
    });
    ui.until("the unreachable computer", |app| {
        app.features.accounts.login.ended_with() == Some("owner_unavailable")
    });
    assert!(ui.tree().contains("can’t be reached"));
    bring(&mut ui, "login-start");
    ui.snap("login-unreachable");
}

#[test]
fn a_sign_in_still_starting_can_be_canceled() {
    let mut ui = accounts();
    save(&ui, "codex", "subscription", "Work");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let mut host = pair(&mut ui);
    // Something that accepts connections and never answers holds sign-in open.
    let address = ui.app().features.accounts.login.address().to_owned();
    host.stop();
    let address = address
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .to_owned();
    let _silent = std::net::TcpListener::bind(address.trim_end_matches('/')).unwrap();
    reach(&mut ui, "login-start", "Start sign-in");
    reach(&mut ui, "login-cancel", "Cancel sign-in");
    ui.until_says("Sign-in: Canceled.");
    assert!(ui.sent("remote.login.cancel"));
}

/// Waiting needs a Linux host and a real provider, so it's arranged here.
#[test]
fn the_sign_in_link_opens_only_on_a_press_and_is_never_shown() {
    let mut ui = accounts();
    save(&ui, "codex", "subscription", "Work");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let _host = pair(&mut ui);
    ui.act(|app| login::arrange(app, "waiting", Some(LINK)));
    assert!(ui.rt().take_url_requests().is_empty());
    no_trace(&mut ui, LINK);
    ui.audit();
    bring(&mut ui, "login-cancel");
    ui.snap("login-waiting");
    reach(&mut ui, "login-open", "Open sign-in page");
    // Compared without printing it, as the link is a secret.
    assert!(ui.rt().take_url_requests() == [LINK]);
    no_trace(&mut ui, LINK);

    assert!(!ui.shows("button", "Copy sign-in link"));
    ui.act(login::fail_to_open);
    ui.audit();
    bring(&mut ui, "login-cancel");
    ui.snap("login-stuck");
    reach(&mut ui, "login-copy", "Copy sign-in link");
    assert!(ui.app().notices.iter().any(|n| n.text.contains("copied")));
    no_trace(&mut ui, LINK);
    ui.act(|app| app.notices.clear());

    // The server doesn't know this one, which is how a restart looks.
    reach(&mut ui, "login-cancel", "Cancel sign-in");
    ui.until("the rejection", |app| {
        let api = app.api.as_ref().unwrap();
        api.log()
            .iter()
            .any(|c| c.method == "remote.login.cancel" && c.failure.is_some())
    });
    ui.act(|app| login::age(app, 0));
    ui.until_says("Sign-in: Expired.");
    assert!(!ui.shows("button", "Open sign-in page"));

    ui.act(|app| login::arrange(app, "waiting", Some("http://localhost:1455/login/x")));
    assert!(ui.tree().contains("unfamiliar link"));
    assert!(!ui.shows("button", "Open sign-in page"));
    ui.audit();
    bring(&mut ui, "login-cancel");
    ui.snap("login-unfamiliar");

    ui.act(|app| login::arrange(app, "waiting", Some(LINK)));
    ui.act(|app| login::age(app, 6 * 60 * 1000));
    ui.until_says("Sign-in: Expired.");
    assert!(!ui.shows("button", "Open sign-in page"));

    ui.act(|app| login::arrange(app, "somethingNew", Some(LINK)));
    assert!(ui.tree().contains("Sign-in: Unknown (somethingNew)."));
    assert!(ui.shows("button", "Cancel sign-in") && !ui.shows("button", "Open sign-in page"));

    ui.act(|app| login::arrange(app, "waiting", Some(LINK)));
    ui.act(App::disconnect);
    no_trace(&mut ui, LINK);
}

#[test]
fn both_screens_fit_the_smallest_window_with_long_names() {
    let mut ui = accounts();
    let long = "A very long account name that someone typed to tell several similar accounts apart";
    save(&ui, "codex", "subscription", long);
    save(&ui, "opencode", "apiKey", "Metered");
    ui.until("both accounts", |app| app.shared.accounts.len() == 2);
    ui.rt().set_viewport((760.0, 480.0), 2.0);
    ui.settle();
    ui.audit();
    ui.snap("accounts-small");
    ui.press("button", "Add account");
    ui.press("radio", "API key");
    ui.audit();
    ui.snap("accounts-add-small");
    ui.press("button", "Cancel");
    settings(&mut ui, Section::General);
    ui.audit();
    ui.snap("general-small");
}

#[test]
fn hidden_characters_in_an_account_name_are_spelled_out() {
    let mut ui = accounts();
    save(&ui, "codex", "subscription", "Work");
    save(&ui, "codex", "subscription", "Work\u{2060}");
    ui.act(|app| app.refresh(&crate::app::Hint::Everything));
    ui.until("both", |app| app.shared.accounts.len() == 2);
    ui.settle();
    let tree = ui.tree();
    assert!(tree.contains("\\u{2060}") && !tree.contains("Work\u{2060}"));
}

#[test]
fn a_reply_after_a_broken_first_turn_says_how_to_go_on() {
    let tools = tempfile::tempdir().unwrap();
    let tool = tools.path().canonicalize().unwrap().join("codex");
    std::fs::copy("/usr/bin/false", &tool).unwrap();
    std::fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let mut ui = accounts_on(Server::with(&[
        "--provider-network",
        "--codex",
        tool.to_str().unwrap(),
    ]));
    let account = ui.call("account.save", json!({"requestId": fresh_id(), "agent": "codex", "auth": "apiKey", "name": "Key", "credential": "sk-synthetic-000000000000"}))["accountId"].clone();
    let thread = ui.call("thread.start", json!({"requestId": fresh_id(), "projectId": null, "location": {"kind":"local"}, "agent": "codex", "accountId": account, "model": null, "access": "none", "prompt": "hello there", "attachmentIds": []}));
    let id = thread["threadId"].as_str().unwrap().to_owned();
    ui.act(|app| app.open_thread(id));
    ui.until("the end of the first turn", |app| {
        app.thread()
            .is_some_and(|t| t.status.activity() == lil_rune_core::model::Activity::Finished)
    });
    ui.fill("Message", "please try again");
    ui.press("button", "Send");
    ui.until_says("The agent can’t continue");
    assert!(!ui.tree().contains("turn.retry"));
}

fn homed() -> (Homed, Ui) {
    let server = Server::start();
    let homed = Homed::start(server.dir.path());
    let (url, token) = (homed.url.clone(), Zeroizing::new(homed.token.clone()));
    let ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    (homed, ui)
}

#[test]
fn a_check_before_connecting_names_the_next_step() {
    let (_home, mut ui) = homed();
    settings(&mut ui, Section::Accounts);
    ui.until_shown("button", "Check Codex");
    ui.press("button", "Add account");
    ui.fill("Name", "Work");
    ui.press("button", "Add");
    ui.until_shown("button", "Check Work");
    ui.press("button", "Check Work");
    ui.until("the check", |app| {
        let id = app.shared.accounts[0].account_id.clone();
        app.features
            .accounts
            .inspection("codex", Some(&id))
            .is_some()
    });
    ui.settle();
    ui.until_says("isn’t connected on this computer yet");
}

#[test]
fn a_removed_key_stays_removed() {
    use crate::recovery::{LOSE_REQUEST, PASS, through};
    let (mut ui, relay) = through();
    settings(&mut ui, Section::Accounts);
    ui.until_shown("button", "Check Codex");
    ui.call(
        "account.save",
        json!({"requestId": "a", "agent": "codex", "auth": "apiKey", "name": "Metered", "credential": "sk-first"}),
    );
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    ui.press("button", "Replace key for Metered");
    type_key(&mut ui, SECRET);
    ui.press("checkbox", BILLING);
    ui.press("checkbox", SHARING);
    relay.set(LOSE_REQUEST);
    ui.press("button", "Save key");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    // They change their mind and take the key away everywhere.
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    ui.press("button", "Remove key for Metered");
    ui.press("button", "Remove key");
    ui.until("both to settle", |app| {
        app.unresolved.is_empty()
            && matches!(
                app.shared.accounts[0].credential_status,
                lil_rune_core::protocol::CredentialStatus::ReauthenticationRequired
            )
    });
}

#[test]
fn a_remote_sign_in_keeps_focus_with_its_buttons() {
    let mut ui = accounts();
    save(&ui, "codex", "subscription", "Work");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let mut host = pair(&mut ui);
    let address = ui.app().features.accounts.login.address().to_owned();
    host.stop();
    let address = address.rsplit('/').next().unwrap().to_owned();
    let _silent = std::net::TcpListener::bind(address).unwrap();
    ui.space("button", "Start sign-in");
    ui.until_focused("Cancel sign-in");
    ui.space("button", "Cancel sign-in");
    ui.until_says("Sign-in: Canceled.");
    ui.until_focused("Start sign-in");
}

#[test]
fn focus_stays_by_a_removed_key_or_shortcut() {
    let mut ui = Ui::start();
    ui.call(
        "account.save",
        json!({"requestId": "k", "agent": "codex", "auth": "apiKey", "name": "Metered",
            "credential": "sk-test"}),
    );
    ui.act(|app| app.go(crate::Route::Settings(crate::Section::Accounts)));
    ui.space("button", "Remove key for Metered");
    ui.said();
    ui.leads("Remove key", "Add key for Metered");
    ui.hears("Key removed");

    set(&ui, "shortcut.newThread", json!("cmd+j"));
    ui.act(|app| app.go(crate::Route::Settings(crate::Section::General)));
    ui.space("button", "Reset New conversation");
    ui.hears("Resetting New conversation");
    let focus = ui.focused();
    assert!(focus.contains("New conversation"), "{focus}");
}

#[test]
fn reconnecting_goes_on_with_a_sign_in() {
    let mut ui = accounts();
    save(&ui, "codex", "subscription", "Work");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let mut host = pair(&mut ui);
    let address = ui.app().features.accounts.login.address().to_owned();
    host.stop();
    let address = address.trim_start_matches("https://");
    let address = address.trim_start_matches("http://").trim_end_matches('/');
    // A computer that takes the call and never answers.
    let _silent = std::net::TcpListener::bind(address).unwrap();
    reach(&mut ui, "login-start", "Start sign-in");
    ui.until_shown("button", "Cancel sign-in");
    ui.reconnect();
    ui.until_shown("button", "Cancel sign-in");
    let before = attempts(&mut ui, "remote.login.read");
    ui.until("another look", move |app| {
        let log = app.api.as_ref().unwrap().log();
        log.iter()
            .filter(|c| c.method == "remote.login.read")
            .count()
            > before + 1
    });
    ui.press("button", "Cancel sign-in");
    ui.until_says("Sign-in: Canceled.");
}

#[test]
fn reconnecting_keeps_the_form_but_not_the_key() {
    let mut ui = accounts();
    ui.press("button", "Add account");
    ui.press("radio", "API key");
    ui.fill("Name", "Work billing");
    type_key(&mut ui, SECRET);
    ui.press("checkbox", BILLING);
    ui.reconnect();
    no_trace(&mut ui, SECRET);
    assert!(ui.tree().contains("Work billing"), "{}", ui.tree());
    let form = &ui.app().features.accounts.form;
    assert!(form.key_is_empty() && !form.agreed());
}

#[test]
fn a_key_cleared_by_a_reconnection_says_so() {
    let mut ui = accounts();
    ui.press("button", "Add account");
    ui.press("radio", "API key");
    type_key(&mut ui, "sk-first-half-");
    ui.come_back();
    ui.until_focused("API key");
    assert!(ui.described().contains("so the key was cleared"));
}

/// Its answer used to find nobody waiting, and the button stayed "Starting…".
#[test]
fn a_sign_in_that_starts_over_a_reconnection_goes_on() {
    use crate::recovery::{Act, tapped};
    for lost in [false, true] {
        let (mut ui, tap) = tapped(Server::start());
        settings(&mut ui, Section::Accounts);
        ui.until_shown("button", "Check Codex");
        save(&ui, "codex", "subscription", "Work");
        ui.act(|app| app.refresh(&Hint::Everything));
        ui.until("the account", |app| app.shared.accounts.len() == 1);
        let _host = pair(&mut ui);
        tap.set("remote.login.start", Act::HoldReply);
        reach(&mut ui, "login-start", "Start sign-in");
        pause(&mut ui, 600);
        ui.reconnect();
        assert!(!ui.shows("button", "Starting…"));
        if lost {
            tap.set("remote.login.start", Act::LoseReply);
            tap.lost();
            ui.until("the loss", |app| app.unresolved.len() == 1);
            tap.pass();
            ui.until_shown("button", "Retry same request");
            ui.press("button", "Retry same request");
        } else {
            tap.pass();
        }
        ui.until("the sign-in", |app| {
            app.unresolved.is_empty() && app.features.accounts.login.session.is_some()
        });
        let start = std::time::Instant::now();
        while attempts(&mut ui, "remote.login.read") == 0 {
            assert!(start.elapsed().as_secs() < 10, "nothing looked at it");
            pause(&mut ui, 50);
        }
    }
}

#[test]
fn an_account_saved_over_a_reconnection_closes_its_form() {
    use crate::recovery::{Act, tapped};
    for name in ["Fresh", "Taken"] {
        let (mut ui, tap) = tapped(Server::start());
        settings(&mut ui, Section::Accounts);
        ui.until_shown("button", "Check Codex");
        save(&ui, "codex", "subscription", "Taken");
        ui.act(|app| app.refresh(&Hint::Everything));
        ui.until("the account", |app| app.shared.accounts.len() == 1);
        ui.press("button", "Add account");
        ui.fill("Name", name);
        tap.set("account.save", Act::HoldReply);
        ui.press("button", "Add");
        pause(&mut ui, 500);
        ui.reconnect();
        assert!(!ui.app().features.accounts.form.is_open());
        tap.pass();
        ui.until("the answer", |app| {
            let mut notices = app.notices.iter();
            notices.any(|notice| notice.text.contains(name))
        });
    }
}

fn pause(ui: &mut Ui, ms: u64) {
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_millis(ms) {
        ui.settle();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Only a list that was read can say that an account is gone.
#[test]
fn an_account_list_that_didnt_load_is_not_a_removed_account() {
    use crate::recovery::{Act, tapped};
    let (ui, tap) = tapped(Server::start());
    let work = ui.call(
        "account.save",
        json!({"requestId": "a", "agent": "codex", "auth": "subscription", "name": "Work"}),
    )["accountId"]
        .clone();
    for (id, key, value) in [
        ("b", "defaultAgent", json!("codex")),
        ("c", "defaultAccountId", work),
    ] {
        ui.call(
            "preferences.set",
            json!({"requestId": id, "key": key, "value": value}),
        );
    }
    tap.set("account.list", Act::LoseReply);
    let mut ui = general_on(ui);
    ui.act(|app| {
        app.features.accounts.accounts = Default::default();
        app.features.accounts.entries.clear();
        app.refresh(&crate::Hint::Everything);
    });
    ui.until("the failure", |app| {
        app.features.accounts.accounts.failure.is_some()
    });
    ui.settle();
    assert!(!ui.tree().contains("no longer exists"));
    assert!(!ui.tree().contains("needs an account."));
    assert!(!ui.shows("button", "Clear the account"));
    ui.audit();
    tap.pass();
    ui.press("button", "Load accounts again");
    ui.until_shown("combobox", "Default account");
    assert!(!ui.tree().contains("no longer exists"));
}

/// Tasks keep starting with the account until it's gone, then fail and use up their runs.
#[test]
fn removing_an_account_names_the_tasks_that_use_it() {
    let mut ui = crate::testing::Ui::start();
    let project = ui.project("sample");
    let id = lil_rune_core::fresh_id;
    let account = ui.call("account.save", serde_json::json!({"requestId": id(), "name": "Work key", "agent": "codex", "auth": "apiKey", "credential": "sk-test-000000000000"}));
    let account = account["accountId"].as_str().unwrap().to_owned();
    ui.call(
        "task.configure",
        serde_json::json!({"requestId": id(), "enabled": true}),
    );
    ui.call("task.create", serde_json::json!({"requestId": id(), "projectId": project, "agent": "codex", "accountId": account, "access": "none", "prompt": "Nightly check", "paused": false,
        "trigger": {"kind": "schedule", "dueAt": crate::app::now_ms() + 86_400_000u64, "repeat": {"intervalSeconds": 86400, "maxRuns": 7}}}));
    ui.act(|app| app.open_settings(crate::Section::Accounts));
    ui.until("the account", |app| {
        app.features.accounts.entry(&account).is_some()
    });
    ui.press("button", "Remove Work key");
    let body = ui.app().confirm.as_ref().unwrap().body.clone();
    assert!(body.contains("Tasks that use it will fail"), "{body}");
}

/// Not having read the list isn't the same as an empty one.
#[test]
fn computers_that_cant_be_listed_arent_said_to_be_missing() {
    use crate::recovery::{Act, tapped};
    let (mut ui, tap) = tapped(Server::start());
    ui.until("the stream", |app| app.live);
    tap.set("device.list", Act::LoseReply);
    settings(&mut ui, Section::Accounts);
    ui.until("the failure", |app| {
        app.features.accounts.login.devices_failed()
    });
    ui.pause();
    assert!(ui.tree().contains("Sign in on another computer"));
    assert!(!ui.tree().contains("No other computers are paired"));
    tap.pass();
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until_says("No other computers are paired");
}

/// The connection drops during a sign-in and comes back `later` ms after it
/// began. The server has kept how it ended all along.
fn told_after(later: u64) -> (Value, String) {
    use crate::recovery::{Act, tapped};

    let (mut ui, tap) = tapped(Server::start());
    settings(&mut ui, Section::Accounts);
    ui.until_shown("button", "Check Codex");
    save(&ui, "codex", "subscription", "Work");
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let _host = pair(&mut ui);
    tap.set("remote.login.read", Act::LoseReply);
    reach(&mut ui, "login-start", "Start sign-in");
    ui.until("the sign-in", |app| {
        app.features.accounts.login.session.is_some()
    });
    let id = ui
        .app()
        .features
        .accounts
        .login
        .session_id()
        .unwrap()
        .to_owned();
    let start = std::time::Instant::now();
    let report = loop {
        let report = ui.call("remote.login.read", json!({"loginId": id}));
        if report["state"] == "failed" {
            break report;
        }
        assert!(start.elapsed().as_secs() < 30, "{report}");
        pause(&mut ui, 50);
    };
    // Away: nothing looks until the app is connected again.
    ui.act(move |app| {
        app.features.accounts.login.forget();
        login::age(app, later);
    });
    ui.reconnect();
    ui.until("the end", |app| !app.features.accounts.login.going());
    // The page shows it once its lists are read again.
    ui.until_says("Sign-in: ");
    // The server still knows.
    assert_eq!(
        ui.call("remote.login.read", json!({"loginId": id}))["state"],
        "failed"
    );
    (report, ui.tree())
}

/// Looked at in time, the server's own reason is shown.
#[test]
fn a_sign_in_that_ended_while_away_is_told_as_it_ended() {
    let (report, tree) = told_after(0);
    assert!(tree.contains("Sign-in: Didn’t work"), "{report} {tree}");
}

/// Looked at six minutes after it began, the app decides by its own clock and
/// never asks, though the server still has the answer.
#[test]
fn a_sign_in_that_ended_while_away_is_not_called_expired() {
    let (report, tree) = told_after(6 * 60 * 1000);
    assert!(
        tree.contains("Sign-in: Didn’t work") && !tree.contains("Sign-in: Expired"),
        "the server says {report}, the app says it expired: {}",
        tree.contains("Sign-in: Expired")
    );
}

#[test]
fn why_a_sign_in_failed_is_heard() {
    let mut ui = accounts();
    save(&ui, "codex", "subscription", "Work");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let _host = pair(&mut ui);
    ui.act(|app| login::arrange(app, "failed", None));
    // A screen reader says only the name of what changed.
    let tree = ui.tree();
    let name = tree.split("Sign-in: Didn’t work. ").nth(1);
    let reason = name.and_then(|rest| rest.split('"').next());
    assert!(reason.is_some_and(|words| words.len() > 20), "{tree}");
}

/// Choosing an agent clears the old account and model first. When one of
/// those replies is lost, the agent itself is never sent, and a retry that
/// succeeds doesn't bring it back.
#[test]
fn a_chosen_agent_isnt_dropped_without_a_word() {
    let (ui, tap) = crate::recovery::tapped(Server::start());
    let mut ui = general_on(ui);
    set(&ui, "defaultAgent", json!("codex"));
    set(&ui, "defaultModel", json!("gpt-5"));
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the model", |app| {
        let now = app.shared.preferences.as_ref();
        now.is_some_and(|p| p.default_model.is_some())
    });
    tap.set("defaultModel", crate::recovery::Act::LoseReply);
    choose(&mut ui, "Default agent", "Claude Code");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    let said = |ui: &mut Ui| {
        let notices: Vec<_> = ui.app().notices.iter().map(|n| n.text.clone()).collect();
        format!("{} {}", notices.join(" / "), ui.tree())
    };
    let first = said(&mut ui);
    ui.press("button", "Retry same request");
    ui.until("the retry", |app| app.unresolved.is_empty());
    ui.hold();
    let now = ui.call("preferences.read", json!({}));
    let all = first + &said(&mut ui);
    let told = all.contains("Change the default agent") || all.contains("all your settings");
    let notices: Vec<_> = ui.app().notices.iter().map(|n| n.text.clone()).collect();
    assert!(
        now["defaultAgent"] == "claude" || told,
        "still {}, model {}, and all that's said is {notices:?}",
        now["defaultAgent"],
        now["defaultModel"],
    );
}

fn named(ui: &mut Ui, role: &str) -> Vec<String> {
    let update = ui.rt().accessibility_tree();
    let nodes = update.nodes.iter();
    nodes
        .filter(|(_, n)| format!("{:?}", n.role()).to_lowercase() == role)
        .map(|(_, n)| n.label().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn checking_a_sign_in_keeps_focus() {
    let mut ui = accounts();
    save(&ui, "codex", "subscription", "Work");
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    let _host = pair(&mut ui);
    ui.act(|app| login::arrange(app, "waiting", Some(LINK)));
    ui.rt().focus_by_role("button", "Open sign-in page");
    ui.settle();
    assert_eq!(ui.focused(), "Open sign-in page");
    ui.act(|app| login::arrange(app, "verifying", Some(LINK)));
    ui.snap("verifying");
    let during = ui.focused();
    let status = named(&mut ui, "status");
    ui.key(rune::Key::Tab);
    let next = ui.focused();
    ui.act(|app| login::arrange(app, "succeeded", None));
    let end = ui.focused();
    assert!(
        !during.is_empty(),
        "focus is lost while checking; status {status:?}, Tab goes to {next:?}, at the end {end:?}"
    );
}

#[test]
fn a_key_without_a_modifier_says_what_to_add() {
    let mut ui = general_on(Ui::start());
    ui.press("button", "Shortcut: New conversation");
    chord(&mut ui, PhysicalKeyCode::KeyJ, Mods::default());
    ui.snap("no-modifier");
    let alerts = named(&mut ui, "alert");
    let tree = ui.tree();
    let words = tree.split("couldn’t be saved").next().unwrap();
    let from = words.len().saturating_sub(80);
    assert!(
        !tree.contains("couldn’t be saved"),
        "alerts {alerts:?}: …{}couldn’t be saved",
        &words[words.ceil_char_boundary(from)..]
    );
}

fn hit(ui: &mut Ui, c: char, shift: bool) {
    let mods = Mods {
        cmd: true,
        logo: true,
        shift,
        ..Mods::default()
    };
    ui.rt().update(move |app, tx| {
        let on_key = crate::shell::spec().on_key.unwrap();
        on_key(
            app,
            &KeyEvent {
                key: rune::Key::Command(c),
                mods,
            },
            tx,
        );
    });
    ui.settle();
    ui.pause();
}

#[test]
fn the_settings_shortcut_says_where_it_led() {
    let mut ui = general_on(Ui::start());
    ui.act(|app| app.go(Route::New));
    ui.until_shown("textbox", "Message");
    ui.rt().focus_by_role("textbox", "Message");
    ui.settle();
    ui.said();
    hit(&mut ui, ',', false);
    assert_eq!(ui.app().route, Route::Settings(Section::General));
    let (focus, said) = (ui.focused(), ui.said());
    assert!(
        !focus.is_empty() && !said.is_empty(),
        "focus {focus:?}, said {said:?}"
    );
}

#[test]
fn defaults_that_clash_are_heard() {
    let mut ui = general_on(Ui::start());
    set(&ui, "shortcut.settings", json!("cmd+n"));
    ui.until_says("does two things");
    let (alerts, status) = (named(&mut ui, "alert"), named(&mut ui, "status"));
    let all = format!("{alerts:?} {status:?}");
    assert!(all.contains("only the first works"), "{all}");
}

#[test]
fn checking_models_in_a_new_conversation_keeps_the_keyboard() {
    let (_homed, mut ui) = homed();
    settings(&mut ui, Section::Accounts);
    ui.until_shown("button", "Check Codex");
    ui.press("button", "Check Codex");
    ui.until("the check", |app| {
        app.features.accounts.inspection("codex", None).is_some()
    });
    ui.press("button", "Add account");
    ui.fill("Name", "Work");
    ui.press("button", "Add");
    ui.press("button", "Use this computer’s sign-in for Work");
    ui.until_shown("button", "Disconnect Work");
    ui.act(|app| app.go(Route::New));
    choose(&mut ui, "Agent", "Codex");
    ui.until_shown("button", "Check models");
    let id = ui.app().shared.accounts[0].account_id.clone();
    ui.space("button", "Check models");
    ui.until("the models", |app| {
        !app.features.accounts.models("codex", Some(&id)).is_empty()
    });
    ui.pause();
    ui.snap("models");
    ui.until_any_focus();
}
