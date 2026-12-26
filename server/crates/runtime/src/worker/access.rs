//! A queued or running provider never inherits new account or file rights.
//! Recheck the original caller and billing method against this exact turn.

use super::{Provider, Sink};
use crate::{Change, Error, Result, accounts, db::Db, devices, threads::queue};
use miso_protocol::{Status, Thread};
use miso_store::kinds;
use tokio::sync::broadcast::error::RecvError;

impl Sink {
    // Subscribe before checking. A revocation must stop even a worker that
    // is waiting for an approval or running a long command.
    pub(super) async fn access_lost(&self) {
        let mut changes = self.app.bus.subscribe();
        while self
            .app
            .lock()
            .is_ok_and(|db| self.authorize_turn(&db).is_ok())
        {
            loop {
                match changes.recv().await {
                    Ok(Change::Project(_) | Change::Thread { .. } | Change::Sidebar) => continue,
                    Ok(Change::Access | Change::Refresh) | Err(RecvError::Lagged(_)) => break,
                    Err(RecvError::Closed) => return,
                }
            }
        }
    }

    pub(super) fn authorize_turn(&self, db: &Db) -> Result<Thread> {
        let (thread, turn) = self.current(db)?;
        if !matches!(thread.status, Status::Running | Status::Waiting)
            || turn.status != thread.status
            || turn.access != thread.access
            || thread.access != self.thread.access
            || thread.project_id != self.thread.project_id
            || thread.agent != self.thread.agent
            || thread.account_id != self.thread.account_id
        {
            return Err(Error::forbidden());
        }

        if let Some(peer) = self.client_id.strip_prefix("device:") {
            // Only the authenticated device transport can issue this grant.
            devices::route(db, peer)?;
        } else if self.client_id.starts_with("task:") {
            // Scheduled runs are authorized by StoredTask::prepare. They
            // have no bearer to revoke and can never use a subscription.
            if self.provider.native() {
                return Err(Error::forbidden());
            }
        } else {
            let grant = queue::original_grant(db, &self.client_id, &thread)?;
            if self.provider.native() && !grant.allows("pairedRun") {
                return Err(Error::forbidden());
            }
        }

        let id = thread.account_id.as_deref().ok_or_else(Error::forbidden)?;
        let native = db
            .local(kinds::NATIVE_SESSION, &thread.thread_id)?
            .unwrap_or(false);
        if native != self.provider.native() {
            return Err(Error::forbidden());
        }
        match (&self.provider, thread.agent.as_str()) {
            (Provider::CodexLogin | Provider::CodexProject, "codex")
            | (Provider::ClaudeLogin | Provider::ClaudeProject, "claude") => {
                accounts::validate_native(db, id, &thread.agent)?;
            }
            (Provider::CodexKey(key), "codex")
            | (Provider::OpenCode(key), "opencode")
            | (Provider::Gemini(key), "gemini")
            | (Provider::Antigravity(key), "antigravity") => {
                if accounts::credential(db, id, &thread.agent)?.as_str() != key.as_str() {
                    return Err(Error::forbidden());
                }
            }
            _ => return Err(Error::forbidden()),
        }
        Ok(thread)
    }
}
