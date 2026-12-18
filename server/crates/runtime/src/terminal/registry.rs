//! Host-local sessions and their post-commit lifecycle.
use super::{Session, unavailable};
use crate::{App, Error, Result, projects::checkout};
use lil_code_protocol::{Grant, Terminal};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};
use zeroize::Zeroizing;

const MAX_TERMINALS: usize = 16;

#[derive(Default)]
pub(crate) struct Registry(Mutex<BTreeMap<String, Arc<Session>>>);

impl Registry {
    fn sessions(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Session>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn check_capacity(&self) -> Result<()> {
        if self.sessions().len() >= MAX_TERMINALS {
            return Err(Error::conflict(
                "terminal_limit",
                "Close a terminal to free a slot",
            ));
        }
        Ok(())
    }

    pub(super) fn get(&self, grant: &Grant, id: &str) -> Result<Arc<Session>> {
        self.sessions()
            .get(id)
            .filter(|s| s.visible(grant))
            .cloned()
            .ok_or_else(Error::missing)
    }

    pub(super) fn list(&self, grant: &Grant, project: Option<&str>) -> Vec<Terminal> {
        self.sessions()
            .values()
            .filter(|s| s.visible(grant) && project.is_none_or(|id| id == s.project))
            .map(|s| s.info())
            .collect()
    }

    pub(crate) fn running(&self) -> bool {
        self.sessions().values().any(|s| s.running())
    }

    pub(crate) fn shutdown(&self) {
        let sessions = std::mem::take(&mut *self.sessions());
        for session in sessions.values() {
            session.stop();
        }
        drop(sessions);
    }
}

/// The session pins an initial checkout identity. Shells can change directory,
/// so this is coordination for managed writers, never a security boundary.
pub(crate) fn overlaps(app: &App, folder: &Path) -> Result<bool> {
    for session in app.terminals.sessions().values() {
        if !session.running() {
            continue;
        }
        if folder.starts_with(&session.cwd) || session.cwd.starts_with(folder) {
            return Ok(true);
        }
        if folder.exists() {
            if checkout::identity(folder)? == session.identity {
                return Ok(true);
            }
            if session.cwd.exists()
                && crate::sandbox::overlaps(folder, &session.cwd).map_err(|_| unavailable())?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

// The API serializes mutations through the database lock. Input becomes
// eligible for delivery only after its Ack and request fingerprint commit.
pub(crate) enum Effect {
    Open(Session),
    Input(String, Zeroizing<Vec<u8>>),
    Close(String),
    Revoke(String),
    Rebind(String),
}

impl Effect {
    pub(crate) fn run(self, app: &Arc<App>) {
        let mut sessions = app.terminals.sessions();
        match self {
            Self::Open(session) => {
                if !app.shutdown.is_cancelled() {
                    let id = session.info().terminal_id;
                    sessions.insert(id, Arc::new(session));
                }
            }
            Self::Input(id, data) => {
                if let Some(session) = sessions.get(&id) {
                    session.enqueue(data);
                }
            }
            Self::Close(id) => {
                sessions.remove(&id);
            }
            Self::Revoke(client) => sessions.retain(|_, s| s.client != client),
            Self::Rebind(project) => sessions.retain(|_, s| s.project != project),
        }
    }
}
