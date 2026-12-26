//! Authenticate against this profile, then authorize the requested scope.
//! Revocation becomes visible to streams and terminals only after commit.

use crate::{
    Change,
    commit::Pending,
    db::Db,
    error::{Error, Result},
    projects::checkout,
    token, uid,
};
use miso_protocol::{Ack, Grant, Issue, Issued, Revoke, Scope};
use miso_store::kinds;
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
    db.read_local(kinds::CLIENT, &blake3::Hash::from_bytes(*hash).to_string())?
        .ok_or_else(Error::auth)
}

pub(super) fn issue(access: &checkout::Access<'_>, p: Issue) -> Result<Pending<Issued>> {
    let db = access.db;
    if p.scopes.is_empty() {
        return Err(Error::invalid("Choose at least one client permission"));
    }
    if p.scopes.contains(&Scope::Organize) && !p.scopes.contains(&Scope::Read) {
        return Err(Error::invalid("Organizing conversations requires read"));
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
        checkout::resolve(access, project, None, false)?;
    }
    if p.scopes.contains(&Scope::Terminal) != p.allow_host_shell {
        return Err(Error::invalid(
            "Choose allowHostShell only when granting full host-user shell access",
        ));
    }
    if let Some(id) = &p.project_id {
        db.read(kinds::PROJECT, id)?;
    }
    if let Some(id) = &p.account_id {
        // An account filter can only narrow a reader. Combining it with
        // execution or approval permissions still requires an explicit run grant.
        if !p.scopes.contains(&Scope::Run)
            && !p
                .scopes
                .iter()
                .all(|s| matches!(s, Scope::Read | Scope::Organize))
        {
            return Err(Error::invalid(
                "Use read, read with organize, or include run for an account",
            ));
        }
        crate::accounts::agent(db, id)?;
    }
    let token = token();
    let client_id = uid();
    let hash = blake3::hash(token.as_bytes()).to_string();
    db.write_local(
        kinds::CLIENT,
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
    db.write_local(kinds::CLIENT_ID, &client_id, &hash)?;
    Ok(Pending::new(Issued { token, client_id }))
}

pub(super) fn revoke(db: &Db, p: Revoke) -> Result<Pending<Ack>> {
    let hash = db
        .read_local(kinds::CLIENT_ID, &p.client_id)?
        .ok_or_else(Error::missing)?;
    db.remove_local(kinds::CLIENT, &hash)?;
    Ok(Pending::new(Ack { ok: true })
        .defer(crate::terminal::Effect::Revoke(p.client_id))
        .authority_changed()
        .notify(Change::Access))
}
