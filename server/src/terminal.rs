//! Native terminals run with the host user's permissions. Keep shell
//! environments, input and output out of receipts, replication and events.
#![deny(unsafe_code)]

mod history;
mod pty;
mod registry;
mod session;

pub(crate) use registry::{Effect, Registry, overlaps};
pub(crate) use session::Session;

use crate::{Error, Result, api::Call, checkout, threads, uid};
use base64::{Engine, engine::general_purpose::STANDARD};
use lil_code_protocol::{
    Access, Ack, CloseTerminal, ListTerminals, OpenTerminal, ReadTerminal, ResizeTerminal,
    Terminal, TerminalInput, TerminalOutput, Terminals, Thread,
};
use std::{path::Path, sync::Arc};
use zeroize::Zeroizing;

const INPUT_LIMIT: usize = 16 * 1024;

fn ended() -> Error {
    Error::conflict("terminal_exited", "This terminal has exited")
}

fn unavailable() -> Error {
    Error::conflict(
        "terminal_unavailable",
        "Cannot open or control this local terminal",
    )
}

impl Call<'_> {
    pub(crate) fn terminal_effect(&mut self, effect: Effect) {
        self.effect = Some(threads::Effect::Terminal(Box::new(effect)));
    }

    pub(crate) fn terminal_open(&mut self, p: OpenTerminal) -> Result<Terminal> {
        let dimensions = pty::size(p.columns, p.rows)?;
        let cwd = checkout::resolve(self, &p.project_id, p.thread_id.as_deref(), false)?;
        for t in self.db.list::<Thread>("thread")? {
            if t.owner_id == self.db.id() && t.status.active() && t.access == Access::Edit {
                let folder = self
                    .db
                    .local::<String>("checkout", &t.thread_id)?
                    .ok_or_else(threads::busy)?;
                let folder = Path::new(&folder);
                if folder.exists() && crate::sandbox::overlaps(folder, &cwd).unwrap_or(true) {
                    return Err(threads::busy());
                }
            }
        }
        let (kind, id) = match p.thread_id.as_deref() {
            Some(id) => ("checkoutIdentity", id),
            None => ("bindingIdentity", p.project_id.as_str()),
        };
        let expected = self
            .db
            .local::<(u64, u64)>(kind, id)?
            .ok_or_else(unavailable)?;
        self.app.terminals.check_capacity()?;
        let info = Terminal {
            terminal_id: uid(),
            project_id: p.project_id,
            thread_id: p.thread_id,
            columns: p.columns,
            rows: p.rows,
            running: true,
            exit_code: None,
            exit_signal: None,
            first_cursor: 0,
            cursor: 0,
        };
        let session = Session::start(
            &cwd,
            expected,
            dimensions,
            info.clone(),
            &self.grant.client_id,
        )
        .map_err(|_| unavailable())?;
        self.terminal_effect(Effect::Open(session));
        Ok(info)
    }

    pub(crate) fn terminal_list(&self, p: ListTerminals) -> Result<Terminals> {
        if p.project_id
            .as_deref()
            .is_some_and(|id| !self.grant.permits(id))
        {
            return Err(Error::forbidden());
        }
        let terminals = self.app.terminals.list(self.grant, p.project_id.as_deref());
        Ok(Terminals { terminals })
    }

    fn writable_terminal(&self, id: &str) -> Result<Arc<Session>> {
        let session = self.app.terminals.get(self.grant, id)?;
        if !session.running() {
            return Err(ended());
        }
        let cwd = checkout::resolve(self, &session.project, session.thread.as_deref(), false)?;
        if threads::identity(&cwd)? != session.identity {
            return Err(unavailable());
        }
        Ok(session)
    }

    pub(crate) fn terminal_read(&self, p: ReadTerminal) -> Result<TerminalOutput> {
        self.app.terminals.get(self.grant, &p.terminal_id)?.read(&p)
    }

    pub(crate) fn terminal_input(&mut self, p: TerminalInput) -> Result<Ack> {
        let encoded = Zeroizing::new(p.data_base64);
        let bad = || Error::invalid("Send 1 to 16384 bytes of standard base64 terminal input");
        if encoded.is_empty() || encoded.len() > INPUT_LIMIT.div_ceil(3) * 4 {
            return Err(bad());
        }
        let data = Zeroizing::new(STANDARD.decode(encoded.as_bytes()).map_err(|_| bad())?);
        if data.len() > INPUT_LIMIT {
            return Err(bad());
        }
        self.writable_terminal(&p.terminal_id)?
            .check_input_capacity()?;
        self.terminal_effect(Effect::Input(p.terminal_id, data));
        Ok(Ack { ok: true })
    }

    pub(crate) fn terminal_resize(&self, p: ResizeTerminal) -> Result<Ack> {
        let dimensions = pty::size(p.columns, p.rows)?;
        self.writable_terminal(&p.terminal_id)?.resize(dimensions)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn terminal_close(&mut self, p: CloseTerminal) -> Result<Ack> {
        self.app.terminals.get(self.grant, &p.terminal_id)?;
        self.terminal_effect(Effect::Close(p.terminal_id));
        Ok(Ack { ok: true })
    }
}
