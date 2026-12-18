//! Owner-only diagnostics. Decide which login may be probed under the
//! database lock, then release it before running any provider process.

mod claude;
mod codex;
mod process;

#[cfg(test)]
mod tests;

use lil_code_protocol::{
    Agent, AgentInspection, Agents, Empty, Grant, InspectAgent, InspectionStatus as Status,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};
use tokio_util::sync::CancellationToken;

use crate::{
    App, Providers, accounts,
    db::Db,
    error::{Error, Result},
};

const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
static SLOTS: Semaphore = Semaphore::const_new(4);

pub(crate) fn inspect_agent(
    app: &Arc<App>,
    grant: &Grant,
    req: InspectAgent,
) -> Result<AgentInspection> {
    if grant.client_id != "owner" {
        return Err(Error::forbidden());
    }
    let probe = {
        let db = app.lock()?;
        Probe::prepare(&db, &app.providers, req)?
    };
    tokio::runtime::Handle::current().block_on(probe.run(&app.shutdown))
}

struct Probe {
    agent: String,
    executable: Option<PathBuf>,
    login: LoginCheck,
}

/// Offline metadata is always isolated from a provider login. A credential
/// conflict takes priority over network readiness and never selects a login.
enum LoginCheck {
    Skip(Status),
    Codex { profile: PathBuf },
    Claude,
}

impl LoginCheck {
    fn for_account(db: &Db, agent: &str, id: Option<&str>, network: bool) -> Result<Self> {
        let Some(id) = id else {
            return Ok(Self::Skip(Status::AccountRequired));
        };
        let mismatch = || Error::conflict("account_mismatch", "Account belongs to another agent");
        if accounts::agent(db, id)? != agent {
            return Err(mismatch());
        }
        let key_agent = accounts::key_agent(db, id)?;
        let bound = accounts::native_bound(db, id, agent)?;
        if key_agent.as_deref().is_some_and(|a| a != agent) {
            return Err(mismatch());
        }
        if bound && key_agent.is_some() {
            return Ok(Self::Skip(Status::CredentialConflict));
        }
        if !network {
            return Ok(Self::Skip(Status::NetworkDisabled));
        }
        if key_agent.is_some() {
            return Ok(Self::Skip(Status::KeyConfigured));
        }
        Ok(match agent {
            "codex" if bound => Self::Codex {
                profile: db.profile().to_owned(),
            },
            "claude" if bound => Self::Claude,
            _ => Self::Skip(Status::ReauthenticationRequired),
        })
    }
}

impl Probe {
    fn prepare(db: &Db, providers: &Providers, req: InspectAgent) -> Result<Self> {
        let agent = req.agent;
        let executable = match agent.as_str() {
            "fake" => None,
            "codex" => providers.codex.clone(),
            "claude" => providers.claude.clone(),
            "opencode" => providers.opencode.clone(),
            _ => return Err(Error::invalid("Unknown agent")),
        };
        let login =
            LoginCheck::for_account(db, &agent, req.account_id.as_deref(), providers.network)?;
        Ok(Self {
            agent,
            executable,
            login,
        })
    }

    async fn run(self, shutdown: &CancellationToken) -> Result<AgentInspection> {
        let mut result = AgentInspection {
            agent: self.agent,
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
            return Ok(result);
        }
        let Some(path) = self.executable else {
            return Ok(result);
        };
        let _permit = SLOTS
            .try_acquire()
            .map_err(|_| Error::conflict("busy", "Diagnostics are busy"))?;
        result.status = tokio::select! {
            _ = shutdown.cancelled() => return Err(Error::conflict("stopping", "Server is stopping")),
            status = inspect(&path, self.login, &mut result) => status,
        };
        result.ready = result.status == Status::Ready;
        Ok(result)
    }
}

async fn inspect(path: &Path, login: LoginCheck, out: &mut AgentInspection) -> Status {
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
    if out.agent == "claude" {
        claude::capabilities(path, out).await;
        if !claude::NATIVE_LOGIN_SUPPORTED {
            return Status::UnsupportedPlatform;
        }
    }
    out.available = true;
    let result = match login {
        LoginCheck::Skip(status) => return status,
        LoginCheck::Codex { profile } => {
            timeout(LOGIN_TIMEOUT, codex::check_login(path, &profile, out)).await
        }
        LoginCheck::Claude => timeout(LOGIN_TIMEOUT, claude::check_login(path)).await,
    };
    match result {
        Ok(Ok(true)) => Status::Ready,
        Ok(Ok(false)) => Status::ReauthenticationRequired,
        // Native launchers refuse an absent or unsafe login before spawning.
        Ok(Err(e)) if e.to_string() == "reauth_required" => Status::ReauthenticationRequired,
        Ok(Err(e)) if e.to_string().contains("signed native Claude") => Status::InvalidExecutable,
        Ok(Err(_)) => Status::ProbeFailed,
        Err(_) => Status::TimedOut,
    }
}

impl crate::api::Call<'_> {
    pub(crate) fn agents(&self, _: Empty) -> Result<Agents> {
        Ok(Agents {
            agents: ["fake", "codex", "opencode", "claude"]
                .into_iter()
                .map(|agent| Agent {
                    agent: agent.into(),
                    available: self.app.providers.available(agent),
                    requires_account: agent != "fake",
                })
                .collect(),
        })
    }
}
