//! An unsent prompt is local to the execution owner. The encrypted private
//! row contains its author ID, never a bearer token or a copy of the grant.
//! A successful dequeue and the new turn have one commit point.

mod dispatch;
mod handlers;
mod steering;
#[cfg(test)]
mod tests;

pub(crate) use dispatch::{advance, settle};
pub(crate) use steering::{Inbox, resolve};

use crate::{
    accounts,
    api::owner_grant,
    db::Db,
    error::{Error, Result},
    threads::{check_prompt, require_owner},
};
use miso_protocol::{Access, Grant, Thread};
use miso_store::kinds;
use serde::{Deserialize, Serialize};

const QUEUE: kinds::Local<Queue> = kinds::Local::new(kinds::private::QUEUE);

#[derive(Default, Serialize, Deserialize)]
struct Queue {
    items: Vec<Entry>,
    paused: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachment_ids: Vec<String>,
    author: String,
    access: Access,
    prompt: String,
}

impl Queue {
    fn get(db: &Db, thread_id: &str) -> Result<Self> {
        Ok(db.read_local(QUEUE, thread_id)?.unwrap_or_default())
    }

    fn save(&self, db: &Db, thread_id: &str) -> Result<()> {
        if self.items.is_empty() {
            return db.remove_local(QUEUE, thread_id);
        }
        if self.items.len() > 32
            || self.items.iter().map(|e| e.prompt.len()).sum::<usize>() > 1024 * 1024
        {
            return Err(Error::conflict(
                "queue_full",
                "A thread can queue 32 prompts and up to 1 MiB in total",
            ));
        }
        db.write_local(QUEUE, thread_id, self)
    }

    fn index(&self, grant: &Grant, id: &str) -> Result<usize> {
        let index = self
            .items
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(Error::missing)?;
        if !grant.allows("admin") && grant.client_id != self.items[index].author {
            return Err(Error::forbidden());
        }
        Ok(index)
    }
}

fn stale_turn() -> Error {
    Error::conflict(
        "stale_turn",
        "The selected turn is no longer available for this operation",
    )
}

// Use the same checks at admission, dequeue, steering and delivery. A run
// grant cannot spend another account's budget or imply checkout permissions.
pub(crate) fn authorize_run(grant: &Grant, thread: &Thread) -> Result<()> {
    if !grant.allows("run")
        || !grant.permits_thread(thread.project_id.as_deref(), thread.account_id.as_deref())
    {
        return Err(Error::forbidden());
    }
    // Only the owner and authenticated full members receive pairedRun.
    if grant.allows("pairedRun") {
        return Ok(());
    }
    if (thread.agent != "fake" || thread.account_id.is_some())
        && (grant.account_id.is_none() || grant.account_id != thread.account_id)
    {
        return Err(Error::forbidden());
    }
    if thread.agent == "fake" {
        return Ok(());
    }
    let permitted = match thread.access {
        Access::None => true,
        Access::Read => grant.allows("fileRead"),
        Access::Edit => grant.allows("fileRead") && grant.allows("fileWrite"),
    };
    if !permitted {
        return Err(Error::forbidden());
    }
    Ok(())
}

pub(crate) fn scope(db: &Db, grant: &Grant, thread: &Thread) -> Result<()> {
    authorize_run(grant, thread)?;
    if !grant.allows("pairedRun")
        && db
            .read_local(kinds::NATIVE_SESSION, &thread.thread_id)?
            .unwrap_or(false)
    {
        return Err(Error::forbidden());
    }
    Ok(())
}

pub(crate) fn original_grant(db: &Db, author: &str, thread: &Thread) -> Result<Grant> {
    let grant = if author == "owner" {
        owner_grant()
    } else {
        let hash: String = db
            .read_local(kinds::CLIENT_ID, author)?
            .ok_or_else(Error::forbidden)?;
        db.read_local(kinds::CLIENT, &hash)?
            .ok_or_else(Error::forbidden)?
    };
    if grant.client_id != author {
        return Err(Error::forbidden());
    }
    scope(db, &grant, thread)?;
    Ok(grant)
}

fn validate_prompt(db: &Db, thread: &Thread, prompt: &str) -> Result<()> {
    check_prompt(prompt)?;
    if let Some(id) = thread.account_id.as_deref() {
        if db
            .read_local(kinds::NATIVE_SESSION, &thread.thread_id)?
            .unwrap_or(false)
        {
            return accounts::validate_native(db, id, &thread.agent);
        }
        match accounts::credential(db, id, &thread.agent) {
            Ok(key) if prompt.contains(key.as_str()) => {
                return Err(Error::invalid("Keep the account credential out of prompts"));
            }
            Ok(_) => {}
            Err(e) if thread.agent == "fake" && e.code == "reauth_required" => {}
            Err(e) => return Err(e),
        }
    } else if thread.agent != "fake" {
        return Err(Error::forbidden());
    }
    Ok(())
}

pub(crate) fn ensure_empty(db: &Db, thread_id: &str) -> Result<()> {
    if !Queue::get(db, thread_id)?.items.is_empty() {
        return Err(Error::conflict(
            "queue_paused",
            "Resume or remove the pending prompts first",
        ));
    }
    Ok(())
}

impl super::Scope<'_> {
    fn queue_thread(&self, id: &str) -> Result<Thread> {
        let thread = self.thread(id)?;
        require_owner(self.db, &thread)?;
        scope(self.db, self.grant, &thread)?;
        Ok(thread)
    }
}
