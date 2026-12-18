//! Owner-only diagnostics. Decide which login may be probed under the
//! database lock, then release it before running any provider process.

#[cfg(test)]
mod tests;

use lil_code_agents::inspect::{self, LoginCheck};
use lil_code_protocol::{
    Agent, AgentInspection, Agents, Empty, Grant, InspectAgent, InspectionStatus as Status,
};
use std::sync::Arc;
use tokio::sync::Semaphore;

use crate::{
    App, accounts,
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
    tokio::runtime::Handle::current().block_on(async {
        let probe = inspect::run(req.agent, executable, login);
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
    })
}

// A credential conflict takes priority over network readiness and never
// authorizes a native login, even if a portable key arrives by replication.
fn login_check(db: &Db, agent: &str, id: Option<&str>, network: bool) -> Result<LoginCheck> {
    let Some(id) = id else {
        return Ok(LoginCheck::Skip(Status::AccountRequired));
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
        return Ok(LoginCheck::Skip(Status::CredentialConflict));
    }
    if !network {
        return Ok(LoginCheck::Skip(Status::NetworkDisabled));
    }
    if key_agent.is_some() {
        return Ok(LoginCheck::Skip(Status::KeyConfigured));
    }
    Ok(match agent {
        "codex" if bound => LoginCheck::Codex {
            profile: db.profile().to_owned(),
        },
        "claude" if bound => LoginCheck::Claude,
        _ => LoginCheck::Skip(Status::ReauthenticationRequired),
    })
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
