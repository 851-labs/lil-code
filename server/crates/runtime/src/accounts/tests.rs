use super::portable::{ApiKey, key_id};
use super::preferences::{set, validate_preference};
use super::*;
use crate::db::replica;
use serde_json::json;

const PASSPHRASE: &str = "synthetic-test-profile";
const MARKER: &str = "fixture-only-never-a-provider-key";

fn account(name: &str, id: Option<&str>, key: Option<&str>) -> SaveAccount {
    SaveAccount {
        request_id: uid(),
        account_id: id.map(String::from),
        name: name.into(),
        agent: "codex".into(),
        auth: None,
        credential: key.map(String::from),
        clear_credential: false,
    }
}

fn setting(key: &str, value: Option<&str>) -> SetPreference {
    SetPreference {
        request_id: uid(),
        key: key.into(),
        value: value.map(String::from),
    }
}

fn transfer(from: &Db, to: &Db) {
    let allowed = replica::Authority {
        founder: &from.id(),
        active: [from.id(), to.id()].into_iter().collect(),
        removed: &Default::default(),
    };
    let batch = replica::export_allowed(from, 0, &allowed).unwrap();
    assert!(!batch.more);
    let tx = to.transaction().unwrap();
    replica::apply(to, batch, &allowed).unwrap();
    tx.commit().unwrap();
}

#[test]
fn project_grants_cannot_list_group_settings_or_accounts() {
    let mut grant = Grant {
        client_id: uid(),
        scopes: vec!["read".into()],
        project_id: Some(uid()),
        account_id: None,
    };
    assert!(matches!(
        group_read(&grant),
        Err(e) if e.code == "forbidden"
    ));
    grant.project_id = None;
    group_read(&grant).unwrap();
    grant.scopes = vec!["run".into()];
    assert!(group_read(&grant).is_err());
    grant.scopes = vec!["admin".into()];
    group_read(&grant).unwrap();
}

#[test]
fn missing_credentials_explain_only_the_supported_sign_in_options() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("profile"), PASSPHRASE).unwrap();
    for (agent, method) in [
        ("codex", AccountAuth::Subscription),
        ("codex", AccountAuth::ApiKey),
        ("claude", AccountAuth::Subscription),
        ("opencode", AccountAuth::ApiKey),
        ("gemini", AccountAuth::ApiKey),
        ("antigravity", AccountAuth::ApiKey),
    ] {
        let mut input = account(&format!("{agent} {method:?}"), None, None);
        input.agent = agent.into();
        input.auth = Some(method);
        let saved = save(&db, input).unwrap();
        assert_eq!(saved.auth, method);
        let Err(error) = credential(&db, &saved.account_id, agent) else {
            panic!("An unconnected account has no credentials");
        };
        assert_eq!(error.code, "reauth_required");
        assert_eq!(
            error.message.contains("sign-in"),
            method == AccountAuth::Subscription
        );
        assert_eq!(
            error.message.contains("API key"),
            method == AccountAuth::ApiKey
        );
        assert_eq!(error.message.contains("Gemini"), uses_gemini_api(agent));
    }
}

#[test]
fn unsupported_auth_combinations_never_write_a_profile_or_key() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("profile"), PASSPHRASE).unwrap();
    let before = db.revision().unwrap();
    for (agent, auth, key) in [
        ("codex", AccountAuth::Subscription, Some(MARKER)),
        ("codex", AccountAuth::None, None),
        ("claude", AccountAuth::ApiKey, None),
        ("claude", AccountAuth::Subscription, Some(MARKER)),
        ("opencode", AccountAuth::Subscription, None),
        ("gemini", AccountAuth::Subscription, None),
        ("antigravity", AccountAuth::Subscription, Some(MARKER)),
        ("fake", AccountAuth::Subscription, None),
        ("fake", AccountAuth::ApiKey, Some(MARKER)),
    ] {
        let mut input = account(agent, None, key);
        input.agent = agent.into();
        input.auth = Some(auth);
        assert!(save(&db, input).is_err());
        assert_eq!(db.revision().unwrap(), before);
    }
}

#[test]
fn paired_gemini_api_accounts_keep_each_agents_credential_separate() {
    let dir = tempfile::tempdir().unwrap();
    let a = Db::open(&dir.path().join("a"), PASSPHRASE).unwrap();
    let b = Db::open(&dir.path().join("b"), PASSPHRASE).unwrap();
    for (agent, other) in [("gemini", "antigravity"), ("antigravity", "gemini")] {
        let key = format!("{MARKER}-{agent}");
        let mut input = account("Fixture", None, Some(&key));
        input.agent = agent.into();
        let before = a.revision().unwrap();
        assert!(save(&a, input.clone()).is_err());
        assert_eq!(a.revision().unwrap(), before);
        input.auth = Some(AccountAuth::ApiKey);
        let id = save(&a, input).unwrap().account_id;
        transfer(&a, &b);
        let view = account_view(&b, profile(&b, &id).unwrap()).unwrap();
        assert_eq!(view.agent, agent);
        assert_eq!(view.provider, "google");
        assert_eq!(view.auth, AccountAuth::ApiKey);
        assert!(matches!(view.credential_status, CredentialStatus::ApiKey));
        assert!(!serde_json::to_string(&view).unwrap().contains(MARKER));
        assert!(credential(&b, &id, agent).unwrap().as_str() == key);
        assert!(matches!(credential(&b, &id, other), Err(e) if e.code == "account_mismatch"));
        assert!(connect(&b, &id, true).is_err());
        let cross = json!({"agent":other,"credential":MARKER}).to_string();
        assert!(validate_record(&b, ACCOUNT, &key_id(&id), &cross, None).is_err());
    }
}

#[test]
fn clearing_a_key_or_renaming_an_account_never_changes_billing() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("profile"), PASSPHRASE).unwrap();
    let mut input = account("Work", None, None);
    input.auth = Some(AccountAuth::ApiKey);
    let id = save(&db, input).unwrap().account_id;
    let updated = save(&db, account("Renamed", Some(&id), Some(MARKER))).unwrap();
    assert_eq!(updated.auth, AccountAuth::ApiKey);
    let mut clear = account("Renamed", Some(&id), None);
    clear.clear_credential = true;
    let cleared = save(&db, clear).unwrap();
    assert_eq!(cleared.auth, AccountAuth::ApiKey);
    let before = db.revision().unwrap();
    for connected in [false, true] {
        assert!(matches!(connect(&db, &id, connected), Err(e) if e.code == "account_mismatch"));
    }
    let mut change = account("Another name", Some(&id), None);
    change.auth = Some(AccountAuth::Subscription);
    assert!(matches!(save(&db, change), Err(e) if e.code == "account_mismatch"));
    let mut change = account("Another name", Some(&id), None);
    change.agent = "opencode".into();
    assert!(matches!(save(&db, change), Err(e) if e.code == "account_mismatch"));
    assert_eq!(db.revision().unwrap(), before);
    assert_eq!(profile(&db, &id).unwrap().name, "Renamed");
    assert_eq!(auth(&db, &id).unwrap(), AccountAuth::ApiKey);
    assert!(!native_bound(&db, &id, "codex").unwrap());
}

#[test]
fn account_remains_private_and_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile");
    let db = Db::open(&path, PASSPHRASE).unwrap();
    let saved = save(&db, account("Work", None, Some(MARKER))).unwrap();
    let public = serde_json::to_value(&saved).unwrap();
    assert_eq!(public["auth"], "apiKey");
    assert_eq!(public["credentialStatus"], "apiKey");
    assert!(!public.to_string().contains(MARKER));
    assert!(!public.as_object().unwrap().contains_key("credential"));
    let id = &saved.account_id;
    assert!(matches!(
        credential(&db, id, "opencode"),
        Err(e) if e.code == "account_mismatch"
    ));
    assert!(matches!(
        save(&db, account("work", None, None)),
        Err(e) if e.code == "duplicate_account"
    ));
    for path in std::fs::read_dir(&path).unwrap() {
        let bytes = std::fs::read(path.unwrap().path()).unwrap();
        assert!(!bytes.windows(MARKER.len()).any(|w| w == MARKER.as_bytes()));
    }
    drop(db);
    let db = Db::open(&path, PASSPHRASE).unwrap();
    assert!(credential(&db, id, "codex").unwrap().as_str() == MARKER);
    let mut clear = account("Work", Some(id), None);
    clear.clear_credential = true;
    let cleared = save(&db, clear).unwrap();
    assert!(matches!(
        cleared.credential_status,
        CredentialStatus::ReauthenticationRequired
    ));
    assert!(matches!(
        credential(&db, id, "codex"),
        Err(e) if e.code == "reauth_required"
    ));
    assert_eq!(profiles(&db).unwrap().len(), 1);
    set(&db, setting("defaultAccountId", Some(id))).unwrap();
    remove(&db, id).unwrap();
    assert!(profiles(&db).unwrap().is_empty());
    assert!(read_preferences(&db).unwrap().default_account_id.is_none());
}

#[test]
fn paired_accounts_and_preferences_merge_offline() {
    let dir = tempfile::tempdir().unwrap();
    let a = Db::open(&dir.path().join("a"), PASSPHRASE).unwrap();
    let b = Db::open(&dir.path().join("b"), PASSPHRASE).unwrap();
    let id = save(&a, account("Work", None, Some(MARKER)))
        .unwrap()
        .account_id;
    transfer(&a, &b);
    assert!(credential(&b, &id, "codex").unwrap().as_str() == MARKER);

    // A rotates a key while B renames that account offline.
    save(&a, account("Work", Some(&id), Some("replacement"))).unwrap();
    set(&a, setting("theme", Some("dark"))).unwrap();
    set(&a, setting("shortcut.stop", Some("Esc"))).unwrap();
    save(&b, account("Company", Some(&id), None)).unwrap();
    set(&b, setting("defaultAgent", Some("codex"))).unwrap();
    set(&b, setting("defaultModel", Some("test-model"))).unwrap();
    set(&b, setting("defaultAccountId", Some(&id))).unwrap();
    set(&b, setting("shortcut.run", Some("Enter"))).unwrap();
    let new_id = save(&b, account("Personal", None, Some(MARKER)))
        .unwrap()
        .account_id;
    transfer(&a, &b);
    transfer(&b, &a);
    for db in [&a, &b] {
        assert_eq!(profile(db, &id).unwrap().name, "Company");
        assert!(credential(db, &id, "codex").unwrap().as_str() == "replacement");
        assert!(credential(db, &new_id, "codex").unwrap().as_str() == MARKER);
        let prefs = read_preferences(db).unwrap();
        assert_eq!(prefs.theme, "dark");
        assert_eq!(prefs.default_agent.as_deref(), Some("codex"));
        assert_eq!(prefs.default_model.as_deref(), Some("test-model"));
        assert_eq!(prefs.default_account_id.as_ref(), Some(&id));
        assert_eq!(prefs.shortcuts["stop"], "Esc");
        assert_eq!(prefs.shortcuts["run"], "Enter");
    }

    set(&a, setting("shortcut.run", None)).unwrap();
    remove(&a, &id).unwrap();
    transfer(&a, &b);
    assert!(credential(&b, &id, "codex").is_err());
    assert_eq!(profiles(&b).unwrap().len(), 1);
    let prefs = read_preferences(&b).unwrap();
    assert!(prefs.default_account_id.is_none());
    assert!(!prefs.shortcuts.contains_key("run"));
    assert_eq!(prefs.shortcuts["stop"], "Esc");
    assert!(matches!(
        b.get::<ApiKey>(ACCOUNT, &key_id(&id)),
        Err(e) if e.code == "not_found"
    ));
}

#[test]
fn malformed_settings_and_credential_shapes_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("profile"), PASSPHRASE).unwrap();
    let validate_record =
        |kind: &str, id: &str, body: &str| super::validate_record(&db, kind, id, body, None);
    let id = uid();
    assert!(
        serde_json::from_value::<SetPreference>(json!({"requestId":"r","key":"theme"})).is_err()
    );
    assert!(
        serde_json::from_value::<SetPreference>(
            json!({"requestId":"r","key":"theme","value":null})
        )
        .is_ok()
    );
    for (key, value) in [
        ("unknown", "x"),
        ("theme", "x"),
        ("shortcut.", "x"),
        ("shortcut.stop", "\n"),
        ("defaultAgent", "unknown"),
        ("defaultAccountId", "x"),
    ] {
        assert!(validate_preference(key, Some(value)).is_err());
    }
    let key = key_id(&id);
    let secret = json!({"agent":"codex","credential":MARKER}).to_string();
    assert!(validate_record(ACCOUNT, &key, &secret).is_ok());
    assert!(validate_record(ACCOUNT, &key, "null").is_ok());
    assert!(validate_record(ACCOUNT, &id, &secret).is_err());
    assert!(validate_record(ACCOUNT, "credential:bad", "null").is_err());
    let positional_key = json!(["codex", MARKER]).to_string();
    assert!(validate_record(ACCOUNT, &key, &positional_key).is_err());
    for malformed in [
        json!([id, "Personal", "codex", "subscription"]),
        json!({"accountId":id,"name":"Personal","agent":"codex"}),
        json!({"accountId":id,"name":"Personal","agent":"codex","auth":{"apiKey":null}}),
    ] {
        assert!(validate_record(ACCOUNT, &id, &malformed.to_string()).is_err());
    }
    assert!(
        validate_record(
            PREFERENCE,
            "theme",
            r#"{"key":"defaultModel","value":"dark"}"#
        )
        .is_err()
    );
    for name in ["", "   ", "one\ntwo", "\u{202e}Work", " Work "] {
        let body =
            json!({"name":name,"accountId":id,"agent":"codex","auth":"subscription"}).to_string();
        assert!(validate_record(ACCOUNT, &id, &body).is_err());
    }
    for text in ["", "bad\rkey", "has space"] {
        let body = json!({"agent":"codex","credential":text}).to_string();
        assert!(validate_record(ACCOUNT, &key, &body).is_err());
    }
}

fn connect(db: &Db, id: &str, connected: bool) -> Result<Account> {
    native::bind_login(
        db,
        BindAccount {
            request_id: uid(),
            account_id: id.into(),
            connected,
        },
    )
}

#[test]
fn native_bindings_are_local_and_never_silently_override_shared_keys() {
    let dir = tempfile::tempdir().unwrap();
    let a = Db::open(&dir.path().join("a"), PASSPHRASE).unwrap();
    let b = Db::open(&dir.path().join("b"), PASSPHRASE).unwrap();
    let id = save(&a, account("Local", None, None)).unwrap().account_id;
    let other = save(&a, account("Other", None, None)).unwrap().account_id;

    let bound = connect(&a, &id, true).unwrap();
    assert!(matches!(
        bound.credential_status,
        CredentialStatus::LocalLogin
    ));
    validate_native(&a, &id, "codex").unwrap();
    assert!(matches!(connect(&a, &other, true), Err(e) if e.code == "login_in_use"));
    assert!(
        matches!(save(&a, account("Local", Some(&id), Some(MARKER))), Err(e) if e.code == "account_mismatch")
    );

    transfer(&a, &b);
    assert!(!native_bound(&b, &id, "codex").unwrap());
    let mut switch = account("Local", Some(&id), None);
    switch.auth = Some(AccountAuth::ApiKey);
    assert!(matches!(save(&b, switch), Err(e) if e.code == "account_mismatch"));
    assert!(
        matches!(save(&b, account("Local", Some(&id), Some(MARKER))), Err(e) if e.code == "account_mismatch")
    );
    let api = save(&b, account("Separate", None, Some(MARKER))).unwrap();
    connect(&b, &id, true).unwrap();
    transfer(&b, &a);

    let view = account_view(&a, profile(&a, &id).unwrap()).unwrap();
    assert!(matches!(
        view.credential_status,
        CredentialStatus::LocalLogin
    ));
    validate_native(&a, &id, "codex").unwrap();
    assert_eq!(view.auth, AccountAuth::Subscription);
    let disconnected = connect(&a, &id, false).unwrap();
    assert!(matches!(
        disconnected.credential_status,
        CredentialStatus::ReauthenticationRequired
    ));
    assert!(matches!(credential(&a, &id, "codex"), Err(e) if e.code == "reauth_required"));
    assert!(credential(&a, &api.account_id, "codex").unwrap().as_str() == MARKER);
    assert!(native_bound(&b, &id, "codex").unwrap());

    connect(&a, &other, true).unwrap();
    remove(&a, &other).unwrap();
    assert!(!native_bound(&a, &other, "codex").unwrap());
}
