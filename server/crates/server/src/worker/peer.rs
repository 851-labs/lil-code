//! Bounded newline-delimited JSON transport for Codex and OpenCode.
//! Keep partial frames and redaction state alive across adapter select loops.

use super::{
    Event, Task, Transcript,
    redaction::{Filter, MetadataGuard, contains_key},
};
use anyhow::{Context, Result, ensure};
use lil_code_protocol::{InteractionEvent, PlanStep};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
};
use zeroize::Zeroizing;

pub(super) struct Peer {
    pub(super) native_login: bool,
    pub(super) filter: Filter,
    pub(super) metadata: MetadataGuard,
    pub(super) input: ChildStdin,
    pub(super) reader: BufReader<ChildStdout>,
    pub(super) buffer: Vec<u8>,
    pub(super) output: Transcript,
    pub(super) key: Zeroizing<String>,
}

impl Peer {
    pub(super) fn connect(child: &mut Child, output: Transcript, task: &Task) -> Result<Self> {
        Ok(Self {
            native_login: task.native_login,
            filter: Filter::default(),
            metadata: MetadataGuard::default(),
            input: child.stdin.take().context("Missing worker stdin")?,
            reader: BufReader::new(child.stdout.take().context("Missing worker stdout")?),
            buffer: vec![],
            output,
            key: task.credential.clone(),
        })
    }

    pub(super) fn plan(&mut self, explanation: Option<String>, steps: Vec<PlanStep>) -> Result<()> {
        let fields = explanation.iter().chain(steps.iter().map(|s| &s.step));
        if !self.metadata.allows(&self.key, fields) {
            return Ok(());
        }
        self.output
            .sink
            .activity(InteractionEvent::PlanUpdated { explanation, steps })
    }

    pub(super) async fn send(&mut self, value: Value) -> Result<()> {
        let mut line = Zeroizing::new(serde_json::to_vec(&value)?);
        line.push(b'\n');
        self.input.write_all(&line).await?;
        Ok(())
    }

    // read_until is cancellation safe. Keep partial bytes across select! polls.
    pub(super) async fn recv(&mut self) -> Result<Value> {
        const LIMIT: usize = 2 * 1024 * 1024;
        let n = (&mut self.reader)
            .take((LIMIT - self.buffer.len()) as u64)
            .read_until(b'\n', &mut self.buffer)
            .await?;
        ensure!(
            n != 0 && self.buffer.last() == Some(&b'\n'),
            "Incomplete or oversized provider response"
        );
        let value = serde_json::from_slice(&self.buffer)?;
        self.buffer.clear();
        Ok(value)
    }

    pub(super) async fn event(&mut self, event: Event) -> Result<()> {
        if self.native_login {
            ensure!(!matches!(event, Event::Tool(_)), "sandbox_unavailable");
            return self.output.emit(event);
        }
        let tool = matches!(event, Event::Tool(_));
        let (Event::Text(mut text) | Event::Tool(mut text)) = event else {
            return self.output.emit(event);
        };
        self.metadata.output(&self.key, &mut text);
        for value in self.filter.feed(&self.key, tool, &text) {
            self.emit_filtered(value)?;
        }
        Ok(())
    }

    fn emit_filtered(&mut self, event: Event) -> Result<()> {
        let event = match event {
            Event::Tool(body) => Event::Tool(format!("Tool\n{body}")),
            other => other,
        };
        self.output.emit(event)
    }

    pub(super) fn approve(
        &self,
        action: Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'static {
        let sink = self.output.sink.clone();
        let reject = self.native_login || contains_key(&action, &self.key);
        async move {
            if reject {
                return Ok(false);
            }
            sink.approve(action).await
        }
    }

    /// Only flush on successful completion. Failed or cancelled providers
    /// cannot make an uncertain credential prefix visible.
    pub(super) fn finish(&mut self, task: &Task) -> Result<()> {
        for event in std::mem::take(&mut self.filter).finish(&task.credential) {
            self.emit_filtered(event)?;
        }
        Ok(())
    }
}
