//! Retire every alias durably before deletion. A crash must never leave a
//! trusted path pointing to a future directory at the same location.

#[cfg(test)]
mod tests;

use crate::{Result, db::Db};
use lil_code_projects::{Error, Identity};
use std::path::Path;

struct Alias {
    thread_id: String,
    identity: Identity,
}

pub(super) fn remove(
    db: &Db,
    path: &Path,
    users: Vec<String>,
    remove: impl FnOnce() -> lil_code_projects::Result<()>,
) -> lil_code_projects::Result<()> {
    let aliases = detach(db, path, users).map_err(|_| Error::Internal)?;
    match remove() {
        Ok(()) => Ok(()),
        Err(Error::WorktreeUncertain) => Err(Error::WorktreeUncertain),
        Err(rejection) => {
            // The final Git command was never issued. Restore only the
            // identities observed under the original profile lock.
            restore(db, path, aliases).map_err(|_| Error::WorktreeUncertain)?;
            Err(rejection)
        }
    }
}

fn detach(db: &Db, path: &Path, users: Vec<String>) -> Result<Vec<Alias>> {
    let tx = db.transaction()?;
    if users.is_empty() || db.checkout_users(path)? != users {
        return Err(Error::WorktreeUnavailable.into());
    }
    let mut aliases = Vec::with_capacity(users.len());
    for id in users {
        let identity = db
            .local("checkoutIdentity", &id)?
            .ok_or(Error::WorktreeUnavailable)?;
        db.forget_checkout(&id)?;
        aliases.push(Alias {
            thread_id: id,
            identity,
        });
    }
    tx.commit()?;
    Ok(aliases)
}

fn restore(db: &Db, path: &Path, aliases: Vec<Alias>) -> Result<()> {
    let tx = db.transaction()?;
    for alias in aliases {
        db.insert_once("checkout", &alias.thread_id, &path)?;
        db.insert_once("checkoutIdentity", &alias.thread_id, &alias.identity)?;
    }
    tx.commit()
}
