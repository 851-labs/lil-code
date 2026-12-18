//! Authenticate against this profile, then authorize the requested scope.
//! Revocation becomes visible to streams and terminals only after commit.

use super::Call;
use crate::{
    Change,
    db::Db,
    error::{Error, Result},
    token, uid,
};
use lil_code_protocol::{Ack, Empty, Grant, Issue, Issued, Project, Revoke, Scope};
use subtle::ConstantTimeEq;

pub(crate) fn owner_grant() -> Grant {
    Grant {
        client_id: "owner".into(),
        scopes: vec!["admin".into()],
        project_id: None,
        account_id: None,
    }
}

pub(crate) fn authenticate(db: &Db, owner: &[u8; 32], hash: &[u8; 32]) -> Result<Grant> {
    if bool::from(owner.ct_eq(hash)) {
        return Ok(owner_grant());
    }
    db.local::<Grant>("client", &blake3::Hash::from_bytes(*hash).to_string())?
        .ok_or_else(Error::auth)
}

impl Call<'_> {
    pub(super) fn current(&self, _: Empty) -> Result<Grant> {
        Ok(self.grant.clone())
    }

    pub(super) fn issue(&mut self, p: Issue) -> Result<Issued> {
        if p.scopes.is_empty() {
            return Err(Error::invalid("Choose at least one client permission"));
        }
        if p.scopes.iter().any(|scope| {
            matches!(
                scope,
                Scope::FileRead
                    | Scope::FileWrite
                    | Scope::Git
                    | Scope::Terminal
                    | Scope::Mcp
                    | Scope::Extension
            )
        }) {
            let project = p
                .project_id
                .as_deref()
                .ok_or_else(|| Error::invalid("Checkout access requires projectId"))?;
            crate::projects::checkout::resolve(self, project, None, false)?;
        }
        if p.scopes.contains(&Scope::Terminal) != p.allow_host_shell {
            return Err(Error::invalid(
                "Choose allowHostShell only when granting full host-user shell access",
            ));
        }
        if let Some(id) = &p.project_id {
            self.db.get::<Project>("project", id)?;
        }
        if let Some(id) = &p.account_id {
            if p.project_id.is_none() || !p.scopes.contains(&Scope::Run) {
                return Err(Error::invalid(
                    "Provider execution requires a project and run scope",
                ));
            }
            crate::accounts::agent(self.db, id)?;
        }
        let token = token();
        let client_id = uid();
        let hash = blake3::hash(token.as_bytes()).to_string();
        self.db.remember(
            "client",
            &hash,
            &Grant {
                client_id: client_id.clone(),
                scopes: p
                    .scopes
                    .into_iter()
                    .map(|s| s.as_str().to_owned())
                    .collect(),
                project_id: p.project_id,
                account_id: p.account_id,
            },
        )?;
        self.db.remember("clientId", &client_id, &hash)?;
        Ok(Issued { token, client_id })
    }

    pub(super) fn revoke(&mut self, p: Revoke) -> Result<Ack> {
        let hash = self
            .db
            .local::<String>("clientId", &p.client_id)?
            .ok_or_else(Error::missing)?;
        self.db.forget("client", &hash)?;
        self.terminal_effect(crate::terminal::Effect::Revoke(p.client_id));
        self.changed = Some(Change::Access);
        Ok(Ack { ok: true })
    }
}
