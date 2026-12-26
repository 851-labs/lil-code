//! Checkout bindings are local. Multiple threads can share one directory,
//! but every user must be accounted for before removing a worktree.

use crate::{Db, Result, SqlResult, kinds};
use rusqlite::params;
use std::path::Path;

impl Db {
    /// A grant that includes a file, terminal or Git permission applies to a
    /// particular trusted binding. Reissue mixed grants after a rebind.
    pub fn revoke_checkout_grants(&self, project_id: &str) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM private WHERE kind=? AND json_extract(body,'$.projectId')=?
                 AND EXISTS (SELECT 1 FROM json_each(body,'$.scopes')
                             WHERE value NOT IN ('read','organize','run','approve'))",
                [kinds::CLIENT.name(), project_id],
            )
            .safe()?;
        Ok(())
    }

    /// Forks and subagents inherit the checkout and choice of sign-in method.
    /// Never copy a provider session, private home, pending prompt or decision.
    pub fn inherit_checkout(&self, source: &str, child: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO private(kind,id,body)
                 SELECT kind,?1,body FROM private WHERE id=?2
                 AND kind IN ('source','checkout','checkoutIdentity','nativeSession')",
                [child, source],
            )
            .safe()?;
        Ok(())
    }

    /// Return all thread IDs bound to the exact checkout path.
    pub fn checkout_users(&self, folder: &Path) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM private WHERE kind=? AND body=? ORDER BY id")
            .safe()?;
        let users = stmt
            .query_map(
                params![kinds::CHECKOUT.name(), serde_json::to_string(folder)?],
                |r| r.get(0),
            )
            .safe()?
            .collect::<rusqlite::Result<Vec<String>>>()
            .safe()?;
        Ok(users)
    }

    /// Remove the checkout path and its trusted directory identity.
    pub fn forget_checkout(&self, thread_id: &str) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM private WHERE kind IN (?,?) AND id=?",
                [
                    kinds::CHECKOUT.name(),
                    kinds::CHECKOUT_IDENTITY.name(),
                    thread_id,
                ],
            )
            .safe()?;
        Ok(())
    }

    /// Limit local undo history without pruning signed reviews or transcripts.
    pub fn prune_checkpoints(&self, keep: u32) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM private WHERE kind='restore' AND id IN (
                    SELECT p.id FROM private p LEFT JOIN records r ON r.kind='patch' AND r.id=p.id
                    WHERE p.kind='restore' ORDER BY r.seq DESC LIMIT -1 OFFSET ?
                 )",
                [keep],
            )
            .safe()?;
        Ok(())
    }
}
