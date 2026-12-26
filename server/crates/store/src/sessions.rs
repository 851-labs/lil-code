//! The session belongs to the execution owner. An initial sign-in rejection
//! is different from losing an established provider conversation.

use crate::{Db, Error, Result, SqlResult};
use rusqlite::{OptionalExtension, params};

impl Db {
    /// Account bound to this device's provider sign-in.
    pub fn native_login(&self, agent: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT account_id FROM native_login WHERE agent=?",
                [agent],
                |r| r.get(0),
            )
            .optional()
            .safe()
    }

    /// Bind the provider after checking for a competing live account.
    pub fn bind_login(&self, agent: &str, account: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO native_login(agent,account_id) VALUES(?,?)",
                [agent, account],
            )
            .safe()?;
        self.changed(|writes| {
            writes.accounts.insert(account.into());
        });
        Ok(())
    }

    /// A retired account cannot disconnect its successor.
    pub fn unbind_login(&self, agent: &str, account: &str) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM native_login WHERE agent=? AND account_id=?",
                [agent, account],
            )
            .safe()?;
        self.changed(|writes| {
            writes.accounts.insert(account.into());
        });
        Ok(())
    }

    /// Read the conversation's pinned billing choice, if established.
    pub fn native_session(&self, thread: &str) -> Result<Option<bool>> {
        self.conn
            .query_row(
                "SELECT native FROM thread_binding WHERE thread_id=? AND native IS NOT NULL",
                [thread],
                |r| r.get(0),
            )
            .optional()
            .safe()
    }

    /// Pin billing at first admission. Later turns cannot change that choice.
    pub fn pin_native_session(&self, thread: &str, native: bool) -> Result<bool> {
        Ok(self
            .conn
            .execute(
                "INSERT INTO thread_binding(thread_id,native) VALUES(?,?)
                 ON CONFLICT(thread_id) DO UPDATE SET native=excluded.native
                 WHERE native IS NULL OR native=excluded.native",
                params![thread, native],
            )
            .safe()?
            == 1)
    }

    /// Discard the old tool policy's resume handle inside the admission transaction.
    pub fn reset_session(&self, thread: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM session WHERE thread_id=?", [thread])
            .safe()?;
        Ok(())
    }

    /// Persist the provider session identifier only on its execution owner.
    pub fn save_session(&self, thread: &str, session: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO session(thread_id,handle) VALUES(?,?)",
                [thread, session],
            )
            .safe()?;
        Ok(())
    }

    /// Remember a rejection only before the provider establishes a session.
    pub fn login_rejected(&self, thread: &str, number: u64) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO session(thread_id,rejected_at) VALUES(?,?)
                 ON CONFLICT(thread_id) DO UPDATE SET rejected_at=excluded.rejected_at
                 WHERE handle IS NULL",
                params![
                    thread,
                    i64::try_from(number).map_err(|_| Error::internal())?
                ],
            )
            .safe()?;
        Ok(())
    }

    /// Read a provider handle without consuming an initial rejection.
    pub fn session_handle(&self, thread: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT handle FROM session WHERE thread_id=? AND handle IS NOT NULL",
                [thread],
                |r| r.get(0),
            )
            .optional()
            .safe()
    }

    /// Consume the exception only when admitting the next explicit prompt.
    /// A failed admission rolls it back along with the receipt and queue.
    pub fn resume_session(&self, thread: &str, number: u64) -> Result<Option<String>> {
        if let Some(session) = self.session_handle(thread)? {
            return Ok(Some(session));
        }
        if let Some(last) = number.checked_sub(1).and_then(|n| i64::try_from(n).ok())
            && self
                .conn
                .execute(
                    "DELETE FROM session WHERE thread_id=? AND rejected_at=?",
                    params![thread, last],
                )
                .safe()?
                == 1
        {
            return Ok(None);
        }
        Err(Error::conflict(
            "resume_unavailable",
            "The provider session is unavailable. Use turn.retry to start a separate thread",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::Db;

    #[test]
    fn sign_out_cannot_replace_an_established_session() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("profile"), "session fixture").unwrap();
        db.save_session("source", "original").unwrap();
        db.login_rejected("source", 2).unwrap();
        assert_eq!(
            db.resume_session("source", 3).unwrap().as_deref(),
            Some("original")
        );
        db.reset_session("source").unwrap();
        assert_eq!(
            db.resume_session("source", 3).unwrap_err().code,
            "resume_unavailable"
        );
    }
}
