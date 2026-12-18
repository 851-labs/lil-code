//! Claude exposes aliases through offline help. Only the bound native
//! status command may use the system login.

use anyhow::{Context, ensure};
use lil_code_protocol::{AgentInspection, AgentModel};
use serde_json::Value;
use std::{path::Path, process::Stdio};

use super::process::{self, Session};
pub(super) use crate::worker::claude::NATIVE_LOGIN_SUPPORTED;
use crate::worker::claude::status_command;

pub(super) const VERSION_ARGS: &[&str] = &["--restricted", "--strict-mcp-config", "--version"];
const HELP_ARGS: &[&str] = &["--restricted", "--strict-mcp-config", "--help"];

pub(super) async fn check_login(path: &Path) -> anyhow::Result<bool> {
    let session = Session::spawn(Stdio::null(), |home, cwd| {
        status_command(path, home, cwd, true)
    })?;
    let (status, bytes) = session.capture().await?;
    let data: Value = serde_json::from_slice(&bytes)?;
    // A signed-out Claude CLI can exit 1 with a structured loggedIn:false.
    ensure!(status.success() || (status.code() == Some(1) && data["loggedIn"] == false));
    native_login(&data)
}

pub(super) fn native_login(data: &Value) -> anyhow::Result<bool> {
    let logged_in = data["loggedIn"]
        .as_bool()
        .context("Missing authentication status")?;
    // API keys, external OAuth tokens and helpers are not native Claude.ai sessions.
    Ok(logged_in && data["authMethod"] == "claude.ai")
}

pub(super) async fn capabilities(path: &Path, out: &mut AgentInspection) {
    let Ok(help) = process::metadata(path, HELP_ARGS).await else {
        return;
    };
    parse_help(&String::from_utf8_lossy(&help), out);
}

fn parse_help(help: &str, out: &mut AgentInspection) {
    let mut flag = "";
    for line in help.lines() {
        let options = line.trim_start();
        if options.starts_with('-') || !line.starts_with(char::is_whitespace) {
            flag = options.split_ascii_whitespace().next().unwrap_or_default();
        }
        if !matches!(flag, "--model" | "--effort") {
            continue;
        }
        let tokens: Vec<_> = options
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .collect();
        if flag == "--model" {
            for alias in ["sonnet", "opus", "haiku", "opusplan"] {
                if tokens.contains(&alias) && !out.models.iter().any(|m| m.id == alias) {
                    out.models.push(AgentModel {
                        id: alias.into(),
                        input_modalities: vec![],
                        default: None,
                        reasoning_efforts: vec![],
                        default_reasoning_effort: None,
                    });
                }
            }
        }
        if flag == "--effort" {
            for level in ["low", "medium", "high", "xhigh", "max"] {
                if tokens.contains(&level) && !out.cli_reasoning_efforts.iter().any(|e| e == level)
                {
                    out.cli_reasoning_efforts.push(level.into());
                }
            }
        }
    }
}
