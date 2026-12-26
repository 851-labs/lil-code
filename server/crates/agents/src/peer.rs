//! Bounded newline-delimited JSON transport for bidirectional CLI adapters.
//! Keep partial frames and redaction state alive across adapter select loops.

pub(crate) mod wire;

use super::{
    Event, Interrupted, Provider, Runtime, Task,
    redaction::{Filter, MetadataGuard},
};
use anyhow::{Context, Result, ensure};
use futures_util::future::BoxFuture;
use miso_protocol::{EntryContent, PlanStep};
use serde_json::Value;
use std::io::{self, ErrorKind};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
};
use zeroize::Zeroizing;

pub(super) struct Peer {
    pub(super) provider: Provider,
    pub(super) access: miso_protocol::Access,
    pub(super) filter: Filter,
    pub(super) metadata: MetadataGuard,
    pub(super) pipes: Pipes,
    pub(super) output: Box<dyn Runtime>,
    pub(super) visible: bool,
    pub(super) plan_id: String,
}

/// Only retain the I/O between turns. Outputs and credential filters belong
/// to one turn and must never reach a later caller.
pub(crate) enum Pipes {
    Direct {
        input: ChildStdin,
        reader: BufReader<ChildStdout>,
        buffer: Vec<u8>,
    },
    Codex(crate::codex::router::Route),
    Acp(crate::acp::router::Route),
}

impl Pipes {
    // No provider message belongs to the next turn until it is submitted.
    // Retire an idle stream on read-ahead, a closed pipe or a pending error.
    pub(crate) fn quiet(&mut self) -> bool {
        use futures_util::FutureExt;
        match self {
            Self::Direct { buffer, reader, .. } => {
                buffer.is_empty() && reader.fill_buf().now_or_never().is_none()
            }
            // A routed endpoint lives for exactly one request.
            Self::Codex(_) | Self::Acp(_) => false,
        }
    }

    pub(crate) fn attach(self, output: Box<dyn Runtime>, task: &Task) -> Peer {
        Peer {
            provider: task.provider.clone(),
            access: task.access,
            filter: Filter::default(),
            metadata: MetadataGuard::default(),
            pipes: self,
            output,
            visible: false,
            plan_id: crate::uid(),
        }
    }
}

impl Peer {
    pub(super) fn connect(
        child: &mut Child,
        output: Box<dyn Runtime>,
        task: &Task,
    ) -> Result<Self> {
        Ok(Pipes::Direct {
            input: child.stdin.take().context("Missing worker stdin")?,
            reader: BufReader::new(child.stdout.take().context("Missing worker stdout")?),
            buffer: vec![],
        }
        .attach(output, task))
    }

    pub(crate) fn detach(self) -> Pipes {
        self.pipes
    }

    pub(super) fn plan(&mut self, explanation: Option<String>, steps: Vec<PlanStep>) -> Result<()> {
        let fields = explanation.iter().chain(steps.iter().map(|s| &s.step));
        if !self.provider.native() && !self.metadata.allows(self.provider.redaction_key(), fields) {
            return Ok(());
        }
        self.output.emit(Event::Entry(
            self.plan_id.clone(),
            EntryContent::Plan { explanation, steps },
        ))
    }

    /// Redact the credential from a whole tool result. Withhold the result
    /// when it would complete a credential begun in an earlier field.
    pub(super) fn clean(&mut self, text: String) -> Option<String> {
        if self.provider.native() {
            return Some(text);
        }
        let key = self.provider.redaction_key();
        let text = text.replace(key, "[redacted]");
        self.metadata.allows(key, [&text]).then_some(text)
    }

    pub(super) async fn send(&mut self, value: Value) -> Result<()> {
        match &mut self.pipes {
            Pipes::Codex(route) => route.send(value).await,
            Pipes::Acp(route) => route.send(value).await,
            Pipes::Direct { input, .. } => {
                let mut line = Zeroizing::new(serde_json::to_vec(&value)?);
                line.push(b'\n');
                input.write_all(&line).await
            }
        }
        .map_err(|err| self.transport_error(err))
    }

    // A closed pipe after visible progress interrupts a turn. Keep startup
    // failures, malformed responses and protocol limits distinct from EOF.
    fn transport_error(&self, error: io::Error) -> anyhow::Error {
        if self.visible
            && matches!(
                error.kind(),
                ErrorKind::BrokenPipe
                    | ErrorKind::UnexpectedEof
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
            )
        {
            Interrupted.into()
        } else {
            error.into()
        }
    }

    // read_until is cancellation safe. Keep partial bytes across select! polls.
    pub(super) async fn recv(&mut self) -> Result<Value> {
        const LIMIT: usize = 2 * 1024 * 1024;
        match &mut self.pipes {
            Pipes::Codex(route) => route.recv().await.map_err(|e| self.transport_error(e)),
            Pipes::Acp(route) => route.recv().await.map_err(|e| self.transport_error(e)),
            Pipes::Direct { reader, buffer, .. } => {
                if let Err(err) = reader
                    .take((LIMIT - buffer.len()) as u64)
                    .read_until(b'\n', buffer)
                    .await
                {
                    return Err(self.transport_error(err));
                }
                if buffer.last() != Some(&b'\n') {
                    ensure!(buffer.len() < LIMIT, "Oversized provider response");
                    return Err(self.transport_error(ErrorKind::UnexpectedEof.into()));
                }
                let value = serde_json::from_slice(buffer)?;
                buffer.clear();
                Ok(value)
            }
        }
    }

    pub(super) async fn event(&mut self, event: Event) -> Result<()> {
        if self.provider.native() {
            return self.emit(event);
        }
        let (origin, mut text) = match event {
            Event::Text(text) => (None, text),
            Event::Codex(id, phase, text) if !text.is_empty() => (Some((id, phase)), text),
            other => return self.emit(other),
        };
        self.metadata
            .output(self.provider.redaction_key(), &mut text);
        for value in self
            .filter
            .feed(self.provider.redaction_key(), origin, &text)
        {
            self.emit(value)?;
        }
        Ok(())
    }

    fn emit(&mut self, event: Event) -> Result<()> {
        let visible = match &event {
            Event::Text(text) | Event::Codex(_, _, text) => !text.is_empty(),
            Event::Steered { prompt, .. } => prompt.as_ref().is_some_and(|s| !s.is_empty()),
            Event::Session(_) | Event::Entry(..) => false,
        };
        self.output.emit(event)?;
        self.visible |= visible;
        Ok(())
    }

    pub(super) fn approve(&self, action: Value) -> BoxFuture<'static, Result<bool>> {
        if !matches!(self.provider, Provider::OpenCode(_))
            || self.provider.contains_credential_in(&action)
        {
            return Box::pin(async { Ok(false) });
        }
        self.output.approve(action)
    }

    /// Only flush on successful completion. Failed or cancelled providers
    /// cannot make an uncertain credential prefix visible.
    pub(super) fn finish(&mut self) -> Result<()> {
        let provider = self.provider.clone();
        for event in std::mem::take(&mut self.filter).finish(provider.redaction_key()) {
            self.emit(event)?;
        }
        Ok(())
    }
}
