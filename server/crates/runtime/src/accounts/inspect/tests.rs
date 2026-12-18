use super::{
    claude::native_login,
    codex::{parse_limits, parse_model, parse_usage},
    process::parse_version,
};
use serde_json::json;

#[test]
fn only_native_claude_logins_are_ready() {
    assert!(native_login(&json!({"loggedIn":true,"authMethod":"claude.ai"})).unwrap());
    for data in [
        json!({"loggedIn":false,"authMethod":"none"}),
        json!({"loggedIn":true}),
        json!({"loggedIn":true,"authMethod":"api_key"}),
        json!({"loggedIn":true,"authMethod":"oauth_token"}),
        json!({"loggedIn":true,"authMethod":"third_party"}),
    ] {
        assert!(!native_login(&data).unwrap());
    }
    assert!(native_login(&json!({"loggedIn":"true"})).is_err());
}

#[test]
fn versions_models_and_defaults_are_sanitized() {
    assert_eq!(
        parse_version(b"codex-cli 0.123.4+custom\nextra").as_deref(),
        Some("0.123.4")
    );
    assert_eq!(parse_version(b"v1.2.3").as_deref(), Some("1.2.3"));
    assert!(parse_version(b"error: synthetic@example.invalid").is_none());
    for model in [
        json!({"model":"gpt-5","hidden":"false","inputModalities":["text"]}),
        json!({"model":"gpt-5","inputModalities":["text"]}),
        json!({"model":"gpt-5","hidden":false,"inputModalities":["image"]}),
        json!({"model":"gpt-5","hidden":false}),
        json!({"id":"gpt-5","hidden":false,"inputModalities":["text"]}),
        json!({"model":"gpt-5@example.invalid","hidden":false,"inputModalities":["text"]}),
        json!({"model":"gpt-user/path","hidden":false,"inputModalities":["text"]}),
        json!({"model":"sk-synthetic","hidden":false,"inputModalities":["text"]}),
    ] {
        assert!(parse_model(&model).is_none());
    }
    let model = parse_model(&json!({
        "model":"gpt-5.2-codex", "hidden":false, "inputModalities":["text"],
        "defaultReasoningEffort":"max",
        "supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"high"}]
    }))
    .unwrap();
    assert_eq!(model.reasoning_efforts, ["high"]);
    assert!(model.default_reasoning_effort.is_none());
}

#[test]
fn missing_usage_stays_unknown_and_only_codex_windows_are_reported() {
    assert!(
        parse_usage(&json!({"summary":{"lifetimeTokens":null,"peakDailyTokens":-1}})).is_none()
    );
    let usage = parse_usage(&json!({"summary":{"peakDailyTokens":0}})).unwrap();
    assert_eq!(usage.peak_daily_tokens, Some(0));
    assert!(usage.lifetime_tokens.is_none());
    let limits = parse_limits(&json!({
        "rateLimits":{"primary":{"usedPercent":40}},
        "rateLimitsByLimitId":{
            "codex":{"primary":{"usedPercent":12,"windowDurationMins":0,"resetsAt":-1},
                    "secondary":{"usedPercent":107}},
            "another":{"primary":{"usedPercent":99}}
        }
    }));
    assert_eq!(
        serde_json::to_value(limits).unwrap(),
        json!([{"window":"primary","usedPercent":12.0}])
    );
}

#[test]
fn only_a_single_bound_login_with_network_can_trigger_an_authenticated_probe() {
    use super::{Db, LoginCheck, Status};
    let temp = tempfile::tempdir().unwrap();
    let db = Db::open(&temp.path().join("profile"), "synthetic-probe-passphrase").unwrap();
    let id = crate::uid();
    let key = format!("credential:{id}");
    db.put(
        "account",
        &id,
        &json!({"accountId":id,"agent":"codex","name":"Sample"}),
    )
    .unwrap();
    let check = |network| LoginCheck::for_account(&db, "codex", Some(&id), network).unwrap();

    assert!(matches!(
        check(true),
        LoginCheck::Skip(Status::ReauthenticationRequired)
    ));
    db.remember("nativeLogin", "codex", &id).unwrap();
    assert!(matches!(
        check(false),
        LoginCheck::Skip(Status::NetworkDisabled)
    ));
    assert!(matches!(check(true), LoginCheck::Codex { profile } if profile == db.profile()));

    // A replicated key can arrive after the owner binds a local login.
    db.put(
        "account",
        &key,
        &json!({"agent":"codex","credential":"test-only"}),
    )
    .unwrap();
    for network in [false, true] {
        assert!(matches!(
            check(network),
            LoginCheck::Skip(Status::CredentialConflict)
        ));
    }
    db.put(
        "account",
        &key,
        &json!({"agent":"opencode","credential":"test-only"}),
    )
    .unwrap();
    assert!(matches!(
        LoginCheck::for_account(&db,"codex",Some(&id), true),
        Err(e) if e.code == "account_mismatch" && e.message == "Account belongs to another agent"
    ));
}
