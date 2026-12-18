//! Authorize host shells and coordinate them with local checkout writers.
//! Never include shell environments, input or output in receipts or events.

pub(crate) use lil_code_terminal::Registry;

use crate::{App, Error, Result, api::Call, projects::checkout, sandbox, threads, uid};
use lil_code_protocol::{
    Access, Ack, CloseTerminal, Grant, ListTerminals, OpenTerminal, ReadTerminal, ResizeTerminal,
    Terminal, TerminalInput, TerminalOutput, Terminals, Thread,
};
use lil_code_terminal::{
    Error as TerminalError, Input, Opening, Origin, PendingInput, Session, Size,
};
use std::{path::Path, sync::Arc};

impl From<TerminalError> for Error {
    fn from(error: TerminalError) -> Self {
        use TerminalError::*;
        let message = error.message();
        match error {
            InvalidSize | InvalidInput | InvalidRead => Self::invalid(message),
            Limit => Self::conflict("terminal_limit", message),
            Busy => Self::conflict("terminal_busy", message),
            Exited => Self::conflict("terminal_exited", message),
            Unavailable => Self::conflict("terminal_unavailable", message),
        }
    }
}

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
    pub(crate) fn defer(self, call: &mut Call<'_>) {
        call.effect = Some(crate::api::Effect::Terminal(Box::new(self)));
    }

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
pub(crate) fn overlaps(app: &App, folder: &Path) -> Result<bool> {
    for session in app.terminals.list() {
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

pub(crate) fn open(call: &mut Call<'_>, p: OpenTerminal) -> Result<Terminal> {
    let size = Size::new(p.columns, p.rows)?;
    let directory = checkout::resolve(call, &p.project_id, p.thread_id.as_deref(), false)?;
    for t in call.db.list::<Thread>("thread")? {
        if t.owner_id == call.db.id() && t.status.active() && t.access == Access::Edit {
            let folder = call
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
    let identity = call.db.local(kind, id)?.ok_or(TerminalError::Unavailable)?;
    let origin = Origin {
        client_id: call.grant.client_id.clone(),
        project_id: p.project_id,
        thread_id: p.thread_id,
        directory,
        identity,
    };
    let (info, opening) = call.app.terminals.open(uid(), origin, size)?;
    Effect::Open(opening).defer(call);
    Ok(info)
}

fn visible(grant: &Grant, origin: &Origin) -> bool {
    grant.permits(&origin.project_id)
        && (grant.allows("admin") || grant.client_id == origin.client_id)
}

pub(crate) fn list(call: &mut Call<'_>, p: ListTerminals) -> Result<Terminals> {
    if p.project_id
        .as_deref()
        .is_some_and(|id| !call.grant.permits(id))
    {
        return Err(Error::forbidden());
    }
    let terminals = call
        .app
        .terminals
        .list()
        .into_iter()
        .filter(|s| visible(call.grant, s.origin()))
        .filter(|s| {
            p.project_id
                .as_deref()
                .is_none_or(|id| id == s.origin().project_id)
        })
        .map(|s| s.info())
        .collect();
    Ok(Terminals { terminals })
}

fn lookup(call: &Call<'_>, id: &str) -> Result<Arc<Session>> {
    call.app
        .terminals
        .get(id)
        .filter(|s| visible(call.grant, s.origin()))
        .ok_or_else(Error::missing)
}

fn writable(call: &Call<'_>, id: &str) -> Result<Arc<Session>> {
    let session = lookup(call, id)?;
    if !session.running() {
        return Err(TerminalError::Exited.into());
    }
    let origin = session.origin();
    let cwd = checkout::resolve(call, &origin.project_id, origin.thread_id.as_deref(), false)?;
    if checkout::identity(&cwd)? != origin.identity {
        return Err(TerminalError::Unavailable.into());
    }
    Ok(session)
}

pub(crate) fn read(call: &mut Call<'_>, p: ReadTerminal) -> Result<TerminalOutput> {
    Ok(lookup(call, &p.terminal_id)?.read(p.cursor, p.limit)?)
}

pub(crate) fn input(call: &mut Call<'_>, p: TerminalInput) -> Result<Ack> {
    let data = Input::decode(p.data_base64)?;
    let frame = writable(call, &p.terminal_id)?.prepare_input(data)?;
    Effect::Input(frame).defer(call);
    Ok(Ack { ok: true })
}

pub(crate) fn resize(call: &mut Call<'_>, p: ResizeTerminal) -> Result<Ack> {
    let size = Size::new(p.columns, p.rows)?;
    writable(call, &p.terminal_id)?.resize(size)?;
    Ok(Ack { ok: true })
}

pub(crate) fn close(call: &mut Call<'_>, p: CloseTerminal) -> Result<Ack> {
    lookup(call, &p.terminal_id)?;
    Effect::Close(p.terminal_id).defer(call);
    Ok(Ack { ok: true })
}

#[test]
fn terminal_errors_preserve_public_codes() {
    use crate::error::Kind::{Conflict, Invalid};
    use TerminalError::*;
    for (error, kind, code) in [
        (InvalidSize, Invalid, "invalid_params"),
        (InvalidInput, Invalid, "invalid_params"),
        (InvalidRead, Invalid, "invalid_params"),
        (Limit, Conflict, "terminal_limit"),
        (Busy, Conflict, "terminal_busy"),
        (Exited, Conflict, "terminal_exited"),
        (Unavailable, Conflict, "terminal_unavailable"),
    ] {
        let public = Error::from(error);
        assert_eq!((public.kind, public.code), (kind, code));
    }
}
