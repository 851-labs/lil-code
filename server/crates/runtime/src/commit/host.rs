//! A changed index, removed directory or PTY window cannot roll back with
//! SQLite. Reserve the caller's ID durably before the operation. An unresolved
//! reservation survives process exit and tells retries to refresh.

use crate::{
    App, Change, Error, Result,
    db::{Db, ReceiptKey},
};
use lil_code_projects::Error as ProjectError;
use serde::Serialize;
use serde_json::Value;

/// Only a known refusal allows later retries. Keep that choice typed
/// until the dispatcher translates the result into a public error.
pub(crate) enum HostFailure {
    Rejected(Error),
    Uncertain,
}

impl From<ProjectError> for HostFailure {
    fn from(error: ProjectError) -> Self {
        match error {
            ProjectError::GitUncertain | ProjectError::WorktreeUncertain => Self::Uncertain,
            other => Self::Rejected(other.into()),
        }
    }
}

impl From<lil_code_terminal::Error> for HostFailure {
    fn from(error: lil_code_terminal::Error) -> Self {
        Self::Rejected(error.into())
    }
}

#[must_use]
pub(crate) struct HostWrite<'a> {
    app: &'a App,
    db: &'a Db,
    key: &'a ReceiptKey<'a>,
    uncertain: fn() -> Error,
}

impl<'a> HostWrite<'a> {
    pub(crate) fn new(
        app: &'a App,
        db: &'a Db,
        key: &'a ReceiptKey<'a>,
        uncertain: fn() -> Error,
    ) -> Self {
        Self {
            app,
            db,
            key,
            uncertain,
        }
    }

    /// Call under the original profile guard, after checking authority.
    /// Only a known rejection before the change can free this request ID.
    pub(crate) fn apply<T: Serialize>(
        self,
        change: Option<Change>,
        write: impl FnOnce() -> std::result::Result<T, HostFailure>,
    ) -> Result<T> {
        self.key.insert(self.db, &Value::Null)?;
        let result = match write() {
            Ok(response) => self
                .key
                .complete(self.db, &response)
                .map(|()| response)
                .map_err(|_| (self.uncertain)()),
            Err(HostFailure::Uncertain) => Err((self.uncertain)()),
            Err(HostFailure::Rejected(e)) => {
                self.key
                    .release_pending(self.db)
                    .map_err(|_| (self.uncertain)())?;
                return Err(e);
            }
        };
        if let Some(change) = change {
            self.app.notify(change);
        }
        result
    }
}
