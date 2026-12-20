//! Sandboxed, read-only provider diagnostics. Only sanitized metadata is
//! returned. Probes never initiate sign-in, token refresh or a model turn.

mod claude;
mod codex;
mod process;

#[cfg(test)]
mod tests;

use lil_code_protocol::{AgentInspection, InspectionStatus as Status};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);

/// Authorization supplied by the caller after checking the account binding.
/// No portable key or other credential material is accepted.
pub enum LoginCheck {
    /// Run offline metadata commands only. A skipped check cannot report ready.
    Skip(Status),
    /// Permit a bound Codex login and read-only model and usage queries.
    Codex {
        /// Private profile root for disposable, recoverable probe directories.
        profile: PathBuf,
    },
    /// Permit a bound native Claude status check on supported systems.
    Claude,
}

/// Inspect a configured provider, or pass no executable for the built-in
/// agent or an unconfigured provider. The caller owns admission and can
/// cancel the probe by dropping this future.
pub async fn run(
    agent: String,
    executable: Option<&Path>,
    login: LoginCheck,
    include_usage: bool,
) -> AgentInspection {
    let mut result = AgentInspection {
        agent,
        path: None,
        version: None,
        available: false,
        ready: false,
        status: Status::NotConfigured,
        models: vec![],
        cli_reasoning_efforts: vec![],
        limits: vec![],
        usage: None,
    };
    if result.agent == "fake" {
        result.status = Status::Ready;
        result.available = true;
        result.ready = true;
        return result;
    }
    let Some(path) = executable else {
        return result;
    };
    result.status = inspect(path, login, include_usage, &mut result).await;
    result.ready = result.status == Status::Ready;
    result
}

async fn inspect(
    path: &Path,
    login: LoginCheck,
    include_usage: bool,
    out: &mut AgentInspection,
) -> Status {
    out.path = process::display_path(path);
    let args: &[&str] = if out.agent == "claude" {
        claude::VERSION_ARGS
    } else {
        &["--version"]
    };
    let version = match process::version(path, args).await {
        Ok(version) => version,
        Err(status) => return status,
    };
    // OpenCode 1 rejects the v2 permission rules before ACP starts. Keep
    // the reported version so the owner can fix the configured executable.
    let incompatible = out.agent == "opencode" && version.starts_with("1.");
    out.version = Some(version);
    if incompatible {
        return Status::InvalidExecutable;
    }
    if out.agent == "claude" && !claude::NATIVE_LOGIN_SUPPORTED {
        claude::capabilities(path, out).await;
        return Status::UnsupportedPlatform;
    }
    out.available = true;
    let result = match (out.agent.as_str(), login) {
        (_, LoginCheck::Skip(status)) if status != Status::Ready => {
            if out.agent == "claude" {
                claude::capabilities(path, out).await;
            }
            return status;
        }
        ("codex", LoginCheck::Codex { profile }) => {
            timeout(
                LOGIN_TIMEOUT,
                codex::check_login(path, &profile, include_usage, out),
            )
            .await
        }
        ("claude", LoginCheck::Claude) => {
            // Offline help and the signed authentication command have
            // independent scratch directories and no shared provider state.
            let (_, status) = tokio::join!(
                claude::capabilities(path, out),
                timeout(LOGIN_TIMEOUT, claude::check_login(path)),
            );
            status
        }
        // Never authorize a login for another provider or infer readiness
        // from a skipped check.
        _ => return Status::ProbeFailed,
    };
    match result {
        Ok(Ok(true)) => Status::Ready,
        Ok(Ok(false)) => Status::ReauthenticationRequired,
        // Native launchers refuse an absent or unsafe login before spawning.
        Ok(Err(e)) if e.to_string() == "reauth_required" => Status::ReauthenticationRequired,
        Ok(Err(e)) if e.to_string().contains("native Claude") => Status::InvalidExecutable,
        Ok(Err(_)) => Status::ProbeFailed,
        Err(_) => Status::TimedOut,
    }
}
