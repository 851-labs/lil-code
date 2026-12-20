use super::{
    Task,
    config::{DISABLED, configure},
    linux::linux_policy,
    native_configuration_valid, requested_model, validate_frame,
};
use crate::Provider;
use lil_code_protocol::{Access, ReasoningEffort};
use serde_json::{Value, json};
use std::path::Path;
use tokio::process::Command;

mod fixture;
mod login;
mod session;

fn config() -> Value {
    let mut c = json!({
        "cli_auth_credentials_store": "file",
        "model_provider": "openai",
        "approval_policy": "never",
        "sandbox_mode": "read-only",
        "web_search": "disabled"
    });
    for flag in DISABLED {
        c["features"][*flag] = json!(false);
    }
    json!({"config":c})
}

#[test]
fn reject_custom_providers_tools_and_missing_controls() {
    assert!(native_configuration_valid(&config()));
    let mut installed = config();
    installed["config"]["chatgpt_base_url"] = json!("https://chatgpt.com/backend-api/");
    assert!(native_configuration_valid(&installed));
    for (field, value) in [
        ("model_provider", json!("other")),
        ("hooks", json!({"run":"sample"})),
        ("mcp_servers", json!({"runner":{}})),
        ("openai_base_url", json!("https://example.invalid")),
        ("chatgpt_base_url", json!("https://example.invalid")),
        ("approval_policy", json!("on-request")),
        ("cli_auth_credentials_store", json!("auto")),
        ("features", json!(null)),
    ] {
        let mut settings = config();
        settings["config"][field] = value;
        assert!(!native_configuration_valid(&settings), "{field}");
    }
    let mut launch = Command::new("fixture");
    configure(&mut launch);
    let args: Vec<_> = launch.as_std().get_args().collect();
    assert!(args.iter().any(|s| *s == "--stdio"));
    for flag in DISABLED {
        let mut settings = config();
        settings["config"]["features"][*flag] = json!(true);
        assert!(!native_configuration_valid(&settings), "{flag}");
        let expected = format!("features.{flag}=false");
        assert!(args.iter().any(|s| *s == expected.as_str()));
    }
}

#[test]
fn key_login_keeps_the_same_tool_restrictions_and_requires_ephemeral_storage() {
    let mut settings = config();
    assert!(!super::key_configuration_valid(&settings));
    settings["config"]["cli_auth_credentials_store"] = json!("ephemeral");
    assert!(super::key_configuration_valid(&settings));
    assert!(!native_configuration_valid(&settings));
    for flag in DISABLED {
        let mut changed = settings.clone();
        changed["config"]["features"][*flag] = json!(true);
        assert!(!super::key_configuration_valid(&changed), "{flag}");
    }
    let provider = Provider::CodexKey(std::sync::Arc::new(zeroize::Zeroizing::new(
        "sample".into(),
    )));
    for frame in [
        json!({"method":"account/updated","params":{"authMode":"chatgpt"}}),
        json!({"id":"a","method":"account/chatgptAuthTokens/refresh"}),
        json!({"method":"item/started","params":{"item":{"type":"commandExecution"}}}),
        json!({"method":"turn/completed","params":{"turn":{"items":[{"type":"fileChange"}]}}}),
    ] {
        assert!(validate_frame(&frame, &provider, Some(Access::Edit)).is_err());
    }
}

#[test]
fn no_native_tools_callbacks_executor_drift_or_auth_mutation() {
    for frame in [
        json!({"id":1,"method":"item/commandExecution/requestApproval"}),
        json!({"id":1,"method":"item/tool/requestUserInput"}),
        json!({"id":1,"method":"account/chatgptAuthTokens/refresh"}),
        json!({"method":"account/updated","params":{"authMode":"apikey"}}),
        json!({"method":"item/completed","params":{"item":{"type":"mcpToolCall"}}}),
        json!({"method":"thread/settings/updated","params":{"threadSettings":{"environments":[{}]}}}),
        json!({"method":"turn/completed","params":{"turn":{"items":[{"type":"fileChange"}]}}}),
        json!({"id":5,"result":{"turn":{"items":[{"type":"commandExecution"}]}}}),
    ] {
        assert!(validate_frame(&frame, &Provider::CodexLogin, Some(Access::None)).is_err());
    }
    let text = json!({
        "method": "turn/completed",
        "params": {"turn": {"items": [{"type": "agentMessage"}]}}
    });
    assert!(validate_frame(&text, &Provider::CodexLogin, Some(Access::None)).is_ok());
}

#[test]
fn model_selection_requires_visibility_and_every_requested_capability() {
    let mut task = Task {
        prompt: "hello".into(),
        image_urls: vec![],
        cwd: "/empty".into(),
        access: lil_code_protocol::Access::None,
        session: None,
        model: None,
        effort: None,
        provider: crate::Provider::CodexLogin,
    };
    let mut model = json!({
        "model": "sample",
        "hidden": false,
        "inputModalities": ["text"],
        "isDefault": true,
        "supportedReasoningEfforts": [{"reasoningEffort": "medium"}]
    });
    assert_eq!(requested_model(&model, &task), Some("sample"));
    model["isDefault"] = json!(false);
    assert!(requested_model(&model, &task).is_none());
    task.model = Some("sample".into());
    task.effort = Some(ReasoningEffort::High);
    assert!(requested_model(&model, &task).is_none());
    task.effort = Some(ReasoningEffort::Medium);
    assert_eq!(requested_model(&model, &task), Some("sample"));
    task.image_urls.push("data:image/png;base64,AA==".into());
    assert!(requested_model(&model, &task).is_none());
    model["inputModalities"] = json!(["image"]);
    assert!(requested_model(&model, &task).is_none());
    model["inputModalities"] = json!(["text", "image"]);
    assert_eq!(requested_model(&model, &task), Some("sample"));
    model["hidden"] = json!(true);
    assert!(requested_model(&model, &task).is_none());
}

#[test]
fn native_uses_no_checkout_or_shell_on_linux() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let cwd = tmp.path().join("empty");
    let src = tmp.path().join("mock-login");
    for network in [false, true] {
        let mut plan = Command::new("/usr/bin/bwrap");
        linux_policy(
            &mut plan,
            Path::new("/opt/fixture"),
            &home,
            &cwd,
            network,
            &src,
        )
        .unwrap();
        let args: Vec<_> = plan.as_std().get_args().collect();
        assert!(args.contains(&std::ffi::OsStr::new("--disable-userns")));
        assert_eq!(args.contains(&std::ffi::OsStr::new("--share-net")), network);
        assert!(!args.iter().any(|s| *s == "/bin" || *s == "/usr/bin"));
        assert!(
            args.windows(3).any(|a| a[0] == "--ro-bind"
                && a[1] == src
                && a[2] == home.join(".codex/auth.json"))
        );
        assert!(
            args.windows(3)
                .any(|a| a[0] == "--ro-bind" && a[1] == cwd && a[2] == cwd)
        );
    }
}

// Run the test binary itself as a native, dependency-free stdio peer.
// No login or installed provider is accessed, even in the parent process.
#[test]
#[ignore = "invoked only inside native_scripted_turns under the platform sandbox"]
fn scripted_peer() {
    fixture::run();
}

#[tokio::test]
async fn native_scripted_turns() {
    session::exercise().await;
}
