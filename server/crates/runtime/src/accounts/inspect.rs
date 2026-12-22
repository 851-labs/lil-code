//! Owner-only diagnostics. Decide which login may be probed under the
//! database lock, then release it before running any provider process.

#[cfg(test)]
mod tests;

use lil_code_agents::inspect::{self, LoginCheck};
use lil_code_protocol::{
    Agent, AgentInspection, Agents, CredentialStatus, Grant, InspectAgent,
    InspectionStatus as Status,
};
use std::sync::Arc;
use tokio::sync::Semaphore;

use crate::{
    App, Providers, accounts,
    db::Db,
    error::{Error, Result},
};

static SLOTS: Semaphore = Semaphore::const_new(4);

pub(crate) fn inspect_agent(
    app: &Arc<App>,
    grant: &Grant,
    req: InspectAgent,
) -> Result<AgentInspection> {
    if grant.client_id != "owner" {
        return Err(Error::forbidden());
    }
    let providers = &app.providers;
    let executable = match req.agent.as_str() {
        "fake" => None,
        "codex" => providers.codex.as_deref(),
        "claude" => providers.claude.as_deref(),
        "opencode" => providers.opencode.as_deref(),
        "gemini" => providers.gemini.as_deref(),
        "antigravity" => providers.antigravity.as_deref(),
        _ => return Err(Error::invalid("Unknown agent")),
    };
    let login = {
        let db = app.lock()?;
        login_check(
            &db,
            &req.agent,
            req.account_id.as_deref(),
            providers.network,
        )?
    };
    let result = tokio::runtime::Handle::current().block_on(async {
        let probe = inspect::run(req.agent, executable, login, req.include_usage);
        // Built-in and unconfigured agents need no subprocess slot.
        if executable.is_none() {
            return Ok(probe.await);
        }
        let _permit = SLOTS
            .try_acquire()
            .map_err(|_| Error::conflict("busy", "Diagnostics are busy"))?;
        tokio::select! {
            _ = app.shutdown.cancelled() => Err(Error::conflict("stopping", "Server is stopping")),
            result = probe => Ok(result),
        }
    })?;
    if result.ready && result.agent != "fake" {
        // A disconnect, removal, or conflicting sync can finish while the
        // native CLI is running. Discard even the metadata from a stale login.
        let db = app.lock()?;
        verify_result(&db, &result.agent, req.account_id.as_deref())?;
    }
    Ok(result)
}

fn verify_result(db: &Db, agent: &str, account: Option<&str>) -> Result<()> {
    let id = account.ok_or_else(Error::forbidden)?;
    accounts::validate_native(db, id, agent).map_err(|_| {
        Error::conflict(
            "reauth_required",
            "The account changed during the sign-in check",
        )
    })
}

// A credential conflict takes priority over network readiness and never
// authorizes a native login, even if a portable key arrives by replication.
fn login_check(db: &Db, agent: &str, id: Option<&str>, network: bool) -> Result<LoginCheck> {
    let Some(id) = id else {
        return Ok(LoginCheck::Skip(Status::AccountRequired));
    };
    let profile = accounts::profile(db, id)?;
    if profile.agent != agent {
        return Err(accounts::account_mismatch());
    }
    Ok(match profile.status(db)? {
        CredentialStatus::CredentialConflict => LoginCheck::Skip(Status::CredentialConflict),
        _ if !network => LoginCheck::Skip(Status::NetworkDisabled),
        CredentialStatus::ApiKey => LoginCheck::Skip(Status::KeyConfigured),
        CredentialStatus::LocalLogin if agent == "codex" => LoginCheck::Codex {
            profile: db.profile().to_owned(),
        },
        CredentialStatus::LocalLogin if agent == "claude" => LoginCheck::Claude,
        _ => LoginCheck::Skip(Status::ReauthenticationRequired),
    })
}

pub(crate) fn agents(providers: &Providers) -> Result<Agents> {
    Ok(Agents {
        agents: ["fake", "codex", "opencode", "claude"]
            .into_iter()
            .chain(
                ["gemini", "antigravity"]
                    .into_iter()
                    .filter(|name| providers.available(name)),
            )
            .map(|agent| Agent {
                agent: agent.into(),
                available: providers.available(agent),
                requires_account: agent != "fake",
            })
            .collect(),
    })
}
