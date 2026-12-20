//! The session belongs to the execution owner. An initial sign-in rejection
//! is different from losing an established provider conversation.

use crate::{Db, Error, Result};

const SESSION: &str = "session";
const LOGIN_REJECTED_AT: &str = "loginRejectedAt";

impl Db {
    /// Discard the old tool policy's resume handle inside the admission transaction.
    pub fn reset_session(&self, thread: &str) -> Result<()> {
        self.forget(SESSION, thread)?;
        self.forget(LOGIN_REJECTED_AT, thread)
    }

    /// Persist the provider session identifier only on its execution owner.
    pub fn save_session(&self, thread: &str, session: &str) -> Result<()> {
        self.remember(SESSION, thread, &session)
    }

    /// All adapters record a session before sending the prompt. Remember a
    /// rejection before that point in the same transaction as the failure.
    pub fn login_rejected(&self, thread: &str, number: u64) -> Result<()> {
        if self.local::<String>(SESSION, thread)?.is_none() {
            self.remember(LOGIN_REJECTED_AT, thread, &number)?;
        }
        Ok(())
    }

    /// Consume the exception only when admitting the next explicit prompt.
    /// A failed admission rolls it back along with the receipt and queue.
    pub fn resume_session(&self, thread: &str, number: u64) -> Result<Option<String>> {
        if let Some(session) = self.local(SESSION, thread)? {
            return Ok(Some(session));
        }
        let rejected = self.local::<u64>(LOGIN_REJECTED_AT, thread)?;
        if rejected.and_then(|last| last.checked_add(1)) == Some(number) {
            self.forget(LOGIN_REJECTED_AT, thread)?;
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
        db.forget(super::SESSION, "source").unwrap();
        assert_eq!(
            db.resume_session("source", 3).unwrap_err().code,
            "resume_unavailable"
        );
    }
}
