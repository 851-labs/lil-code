//! A revoked grant cannot authenticate again. Its ID is still known so
//! repeating revocation after a rebind succeeds.

use crate::{Db, Error, Result, SqlResult, json_column};
use miso_protocol::Grant;
use rusqlite::{OptionalExtension, Row, params};
use zeroize::Zeroizing;

fn grant(row: &Row<'_>) -> rusqlite::Result<Grant> {
    Ok(Grant {
        client_id: row.get(0)?,
        project_id: row.get(1)?,
        account_id: row.get(2)?,
        scopes: json_column(row, 3)?,
    })
}

impl Db {
    /// Register both ways of looking up the grant in one insert.
    pub fn issue_client(&self, hash: &[u8; 32], grant: &Grant) -> Result<()> {
        let uses_checkout = grant
            .scopes
            .iter()
            .any(|s| !matches!(s.as_str(), "read" | "organize" | "run" | "approve"));
        let scopes = Zeroizing::new(serde_json::to_string(&grant.scopes)?);
        self.conn
            .execute(
                "INSERT INTO client(id,hash,project_id,account_id,scopes,uses_checkout)
                 VALUES(?,?,?,?,?,?)",
                params![
                    grant.client_id,
                    hash,
                    grant.project_id,
                    grant.account_id,
                    scopes.as_str(),
                    uses_checkout
                ],
            )
            .safe()?;
        Ok(())
    }

    /// Authenticate an issued bearer by its digest.
    pub fn client_by_hash(&self, hash: &[u8; 32]) -> Result<Option<Grant>> {
        self.conn
            .query_row(
                "SELECT id,project_id,account_id,scopes FROM client WHERE hash=? AND revoked=0",
                [hash],
                grant,
            )
            .optional()
            .safe()
    }

    /// Recheck an issued grant before resuming work on its behalf.
    pub fn client_by_id(&self, id: &str) -> Result<Option<Grant>> {
        self.conn
            .query_row(
                "SELECT id,project_id,account_id,scopes FROM client WHERE id=? AND revoked=0",
                [id],
                grant,
            )
            .optional()
            .safe()
    }

    /// Revoking an already revoked client succeeds. An unknown ID fails.
    pub fn revoke_client(&self, id: &str) -> Result<()> {
        if let Some(observer) = &self.observer {
            observer.revoking();
        }
        if self
            .conn
            .execute("UPDATE client SET revoked=1 WHERE id=?", [id])
            .safe()?
            == 0
        {
            return Err(Error::missing());
        }
        Ok(())
    }

    /// Revoke grants with checkout permissions when a project is rebound.
    pub fn revoke_checkout_grants(&self, project: &str) -> Result<()> {
        let count = self
            .conn
            .execute(
                "UPDATE client SET revoked=1 WHERE project_id=? AND uses_checkout AND revoked=0",
                [project],
            )
            .safe()?;
        if count != 0
            && let Some(observer) = &self.observer
        {
            observer.revoking();
        }
        Ok(())
    }

    /// More than one client can upload the same immutable attachment.
    pub fn record_upload(&self, client: &str, attachment: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO upload(client_id,attachment_id) VALUES(?,?) ON CONFLICT DO NOTHING",
                [client, attachment],
            )
            .safe()?;
        Ok(())
    }

    /// Check upload ownership independently of conversation access.
    pub fn uploaded_by(&self, client: &str, attachment: &str) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM upload WHERE client_id=? AND attachment_id=?)",
                [client, attachment],
                |r| r.get(0),
            )
            .safe()
    }
}
