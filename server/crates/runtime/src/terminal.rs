//! Authorize host shells and coordinate them with local checkout writers.
//! Never include shell environments, input or output in receipts or events.

pub(crate) use lil_code_terminal::Registry;

#[cfg(test)]
mod tests;

use crate::{
    App, Error, Result,
    commit::{HostWrite, Pending},
    projects::checkout,
    sandbox, threads, uid,
};
use lil_code_protocol::{
    Access, Ack, CloseTerminal, ListTerminals, OpenTerminal, ReadTerminal, ResizeTerminal,
    Terminal, TerminalInput, TerminalOutput, Terminals, Thread,
};
use lil_code_terminal::{
    Error as TerminalError, Input, Opening, Origin, PendingInput, Session, Size,
};
use std::{path::Path, sync::Arc};

// Only publish the new session, deliver input or invalidate shells after
// the command and its receipt commit. Dropping a failed call cancels them.
pub(crate) enum Effect {
    Open(Opening),
    Input(PendingInput),
    Close(String),
    Revoke(String),
    Rebind(String),
}

impl Effect {
    pub(crate) fn run(self, app: &App) {
        let terminals = &app.terminals;
        match self {
            Self::Open(opening) => {
                if !app.shutdown.is_cancelled() {
                    terminals.publish(opening);
                }
            }
            Self::Input(frame) => frame.deliver(),
            Self::Close(id) => terminals.close_where(|key, _| key == id),
            Self::Revoke(client) => terminals.close_where(|_, origin| origin.client_id == client),
            Self::Rebind(project) => {
                terminals.close_where(|_, origin| origin.project_id == project)
            }
        }
    }
}

// A shell can change directories. Its initial checkout only coordinates
// managed writes and does not confine the host-user shell.
pub(crate) fn overlaps(terminals: &Registry, folder: &Path) -> Result<bool> {
    for session in terminals.list() {
        if !session.running() {
            continue;
        }
        let origin = session.origin();
        let cwd = &origin.directory;
        if folder.starts_with(cwd) || cwd.starts_with(folder) {
            return Ok(true);
        }
        if folder.exists() {
            if checkout::identity(folder)? == origin.identity {
                return Ok(true);
            }
            if cwd.exists()
                && sandbox::overlaps(folder, cwd).map_err(|_| TerminalError::Unavailable)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(crate) fn open(access: &checkout::Access<'_>, p: OpenTerminal) -> Result<Pending<Terminal>> {
    let size = Size::new(p.columns, p.rows)?;
    let directory = checkout::resolve(access, &p.project_id, p.thread_id.as_deref(), false)?;
    for t in access.db.list::<Thread>("thread")? {
        if t.owner_id == access.db.id() && t.status.active() && t.access == Access::Edit {
            let folder = access
                .db
                .local::<String>("checkout", &t.thread_id)?
                .ok_or_else(threads::busy)?;
            let folder = Path::new(&folder);
            if folder.exists() && sandbox::overlaps(folder, &directory).unwrap_or(true) {
                return Err(threads::busy());
            }
        }
    }
    let (kind, id) = match p.thread_id.as_deref() {
        Some(id) => ("checkoutIdentity", id),
        None => ("bindingIdentity", p.project_id.as_str()),
    };
    let identity = access
        .db
        .local(kind, id)?
        .ok_or(TerminalError::Unavailable)?;
    let origin = Origin {
        client_id: access.grant.client_id.clone(),
        project_id: p.project_id,
        thread_id: p.thread_id,
        directory,
        identity,
    };
    let (info, opening) = access.terminals.open(uid(), origin, size)?;
    Ok(Pending::new(info).defer(Effect::Open(opening)))
}

fn visible(access: &checkout::Access<'_>, origin: &Origin) -> Result<bool> {
    let grant = access.grant;
    if !grant.permits(&origin.project_id)
        || (!grant.allows("admin") && grant.client_id != origin.client_id)
    {
        return Ok(false);
    }
    if grant.account_id.is_some()
        && let Some(id) = &origin.thread_id
    {
        let thread = access.db.get("thread", id)?;
        return Ok(access.permits_thread(&origin.project_id, &thread));
    }
    Ok(true)
}

pub(crate) fn list(access: &checkout::Access<'_>, p: ListTerminals) -> Result<Terminals> {
    if p.project_id
        .as_deref()
        .is_some_and(|id| !access.grant.permits(id))
    {
        return Err(Error::forbidden());
    }
    let mut terminals = Vec::new();
    for session in access.terminals.list() {
        let origin = session.origin();
        if p.project_id
            .as_deref()
            .is_none_or(|id| id == origin.project_id)
            && visible(access, origin)?
        {
            terminals.push(session.info());
        }
    }
    Ok(Terminals { terminals })
}

fn lookup(access: &checkout::Access<'_>, id: &str) -> Result<Arc<Session>> {
    let session = access.terminals.get(id).ok_or_else(Error::missing)?;
    if !visible(access, session.origin())? {
        return Err(Error::missing());
    }
    Ok(session)
}

fn writable(access: &checkout::Access<'_>, id: &str) -> Result<Arc<Session>> {
    let session = lookup(access, id)?;
    if !session.running() {
        return Err(TerminalError::Exited.into());
    }
    let origin = session.origin();
    let cwd = checkout::resolve(
        access,
        &origin.project_id,
        origin.thread_id.as_deref(),
        false,
    )?;
    if checkout::identity(&cwd)? != origin.identity {
        return Err(TerminalError::Unavailable.into());
    }
    Ok(session)
}

pub(crate) fn read(access: &checkout::Access<'_>, p: ReadTerminal) -> Result<TerminalOutput> {
    Ok(lookup(access, &p.terminal_id)?.read(p.cursor, p.limit)?)
}

pub(crate) fn input(access: &checkout::Access<'_>, p: TerminalInput) -> Result<Pending<Ack>> {
    let data = Input::decode(p.data_base64)?;
    let frame = writable(access, &p.terminal_id)?.prepare_input(data)?;
    Ok(Pending::new(Ack { ok: true }).defer(Effect::Input(frame)))
}

pub(crate) fn resize(
    access: &checkout::Access<'_>,
    p: ResizeTerminal,
    write: HostWrite<'_>,
) -> Result<Ack> {
    let size = Size::new(p.columns, p.rows)?;
    let session = writable(access, &p.terminal_id)?;
    write.apply(None, || {
        session.resize(size)?;
        Ok(Ack { ok: true })
    })
}

pub(crate) fn close(access: &checkout::Access<'_>, p: CloseTerminal) -> Result<Pending<Ack>> {
    lookup(access, &p.terminal_id)?;
    Ok(Pending::new(Ack { ok: true }).defer(Effect::Close(p.terminal_id)))
}

pub(crate) fn resize_uncertain() -> Error {
    Error::conflict(
        "resize_uncertain",
        "The window size may have changed. Refresh terminal.read before resizing again",
    )
}
