//! Bounded newline-delimited JSON transport for Codex and OpenCode.
//! Keep partial frames and redaction state alive across adapter select loops.

use super::{
    Event, Interrupted, Provider, Task, Transcript,
    redaction::{Filter, MetadataGuard, contains_key},
};
use anyhow::{Context, Result, ensure};
use lil_code_protocol::{InteractionEvent, PlanStep};
use serde_json::Value;
use std::io::{self, ErrorKind};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
};
use zeroize::Zeroizing;

pub(super) struct Peer {
    pub(super) provider: Provider,
    pub(super) filter: Filter,
    pub(super) metadata: MetadataGuard,
    pub(super) input: ChildStdin,
    pub(super) reader: BufReader<ChildStdout>,
    pub(super) buffer: Vec<u8>,
    pub(super) output: Transcript,
}

impl Peer {
    pub(super) fn connect(child: &mut Child, output: Transcript, task: &Task) -> Result<Self> {
        Ok(Self {
            provider: task.provider.clone(),
            filter: Filter::default(),
            metadata: MetadataGuard::default(),
            input: child.stdin.take().context("Missing worker stdin")?,
            reader: BufReader::new(child.stdout.take().context("Missing worker stdout")?),
            buffer: vec![],
            output,
        })
    }

    pub(super) fn plan(&mut self, explanation: Option<String>, steps: Vec<PlanStep>) -> Result<()> {
        let fields = explanation.iter().chain(steps.iter().map(|s| &s.step));
        if !self.metadata.allows(self.provider.redaction_key(), fields) {
            return Ok(());
        }
        self.output
            .sink
            .activity(InteractionEvent::PlanUpdated { explanation, steps })
    }

    pub(super) async fn send(&mut self, value: Value) -> Result<()> {
        let mut line = Zeroizing::new(serde_json::to_vec(&value)?);
        line.push(b'\n');
        self.input
            .write_all(&line)
            .await
            .map_err(|err| self.transport_error(err))
    }

    // A closed pipe after visible progress interrupts a turn. Keep startup
    // failures, malformed responses and protocol limits distinct from EOF.
    fn transport_error(&self, error: io::Error) -> anyhow::Error {
        if self.output.bytes != 0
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
        (&mut self.reader)
            .take((LIMIT - self.buffer.len()) as u64)
            .read_until(b'\n', &mut self.buffer)
            .await
            .map_err(|err| self.transport_error(err))?;
        if self.buffer.last() != Some(&b'\n') {
            ensure!(self.buffer.len() < LIMIT, "Oversized provider response");
            return Err(self.transport_error(ErrorKind::UnexpectedEof.into()));
        }
        let value = serde_json::from_slice(&self.buffer)?;
        self.buffer.clear();
        Ok(value)
    }

    pub(super) async fn event(&mut self, event: Event) -> Result<()> {
        if self.provider.native() {
            ensure!(!matches!(event, Event::Tool(_)), "sandbox_unavailable");
            return self.output.emit(event);
        }
        let tool = matches!(event, Event::Tool(_));
        let (Event::Text(mut text) | Event::Tool(mut text)) = event else {
            return self.output.emit(event);
        };
        self.metadata
            .output(self.provider.redaction_key(), &mut text);
        for value in self.filter.feed(self.provider.redaction_key(), tool, &text) {
            Self::emit_filtered(&mut self.output, value)?;
        }
        Ok(())
    }

    fn emit_filtered(output: &mut Transcript, event: Event) -> Result<()> {
        let event = match event {
            Event::Tool(body) => Event::Tool(format!("Tool\n{body}")),
            other => other,
        };
        output.emit(event)
    }

    pub(super) fn approve(
        &self,
        action: Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'static {
        let sink = self.output.sink.clone();
        let reject = self.provider.native() || contains_key(&action, self.provider.redaction_key());
        async move {
            if reject {
                return Ok(false);
            }
            sink.approve(action).await
        }
    }

    /// Only flush on successful completion. Failed or cancelled providers
    /// cannot make an uncertain credential prefix visible.
    pub(super) fn finish(&mut self) -> Result<()> {
        for event in std::mem::take(&mut self.filter).finish(self.provider.redaction_key()) {
            Self::emit_filtered(&mut self.output, event)?;
        }
        Ok(())
    }
}
