//! The launch flags and config/read allowlist must agree. Agent discovery
//! uses this same check before requesting metadata about the signed-in account.
use serde_json::Value;
use tokio::process::Command;

pub(super) const DISABLED: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "view_image",
    "hooks",
    "apps",
    "plugins",
    "multi_agent",
    "code_mode",
    "js_repl",
    "memories",
    "image_generation",
    "browser_use",
    "computer_use",
];

/// Check that the effective configuration matches the restricted launch.
pub(crate) fn native_configuration_valid(result: &Value) -> bool {
    restricted_configuration(result, "file")
}

pub(crate) fn key_configuration_valid(result: &Value) -> bool {
    restricted_configuration(result, "ephemeral")
}

fn restricted_configuration(result: &Value, store: &str) -> bool {
    let c = &result["config"];
    c["cli_auth_credentials_store"] == store
        && c["sandbox_mode"] == "read-only"
        && c["approval_policy"] == "never"
        && c["model_provider"] == "openai"
        && c["web_search"] == "disabled"
        && DISABLED.iter().all(|k| c["features"][*k] == false)
        && ["openai_base_url", "notify", "model_instructions_file"]
            .iter()
            .all(|k| c[*k].is_null())
        && (c["chatgpt_base_url"].is_null()
            || c["chatgpt_base_url"] == "https://chatgpt.com/backend-api/")
        && ["model_providers", "mcp_servers", "hooks", "plugins"]
            .iter()
            .all(|k| c[*k].is_null() || c[*k].as_object().is_some_and(|v| v.is_empty()))
}

pub(super) fn configure(cmd: &mut Command) {
    cmd.args([
        "app-server",
        "--stdio",
        "--strict-config",
        "-c",
        r#"cli_auth_credentials_store="file""#,
    ]);
    restricted_options(cmd);
}

// The sandbox launcher already sets app-server and ephemeral authentication
// for an API key. Never replace its credential store with the native login.
pub(crate) fn restrict(cmd: &mut Command) {
    cmd.args(["--stdio", "--strict-config"]);
    restricted_options(cmd);
}

fn restricted_options(cmd: &mut Command) {
    for config in [
        r#"model_provider="openai""#,
        r#"sandbox_mode="read-only""#,
        r#"approval_policy="never""#,
        r#"web_search="disabled""#,
        "allow_login_shell=false",
        "include_environment_context=false",
        "project_doc_max_bytes=0",
    ] {
        cmd.args(["-c", config]);
    }
    for flag in DISABLED.iter().chain(
        [
            "shell_snapshot",
            "shell_snapshot_v2",
            "plugin_hooks",
            "request_permissions_tool",
            "multi_env_copy_file",
            "multi_agent_v2",
            "remote_control",
        ]
        .iter(),
    ) {
        cmd.arg("-c").arg(format!("features.{flag}=false"));
    }
}
