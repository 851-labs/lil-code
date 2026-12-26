//! Ordered conversation entries. The initial user prompt has position
//! one. An accepted steering prompt starts a new assistant text boundary.

use super::{Interrupted, Provider, Sink};
use crate::{
    db::Db,
    threads::{interaction, queue},
};
use anyhow::{Result, ensure};
use futures_util::{
    future::BoxFuture,
    stream::{self, BoxStream},
};
use miso_agents::{Delivery, Event, ProjectResult, ProjectTool, Runtime};
use miso_protocol::{Access, EntryContent, MessagePhase, QuestionAnswer, QuestionField};
use miso_store::kinds;
use serde_json::Value;
use std::collections::HashMap;

const TURN_BYTES: usize = 2 * 1024 * 1024;
const EVENT_BYTES: usize = 256 * 1024;
const MERGE_BYTES: usize = 32 * 1024;

pub(super) struct Transcript {
    sink: Sink,
    authority: Option<u64>,
    source: Option<u64>,
    codex: HashMap<u64, Parts>,
    bytes: usize,
}

#[derive(Default)]
struct Parts {
    phase: Option<MessagePhase>,
    ids: Vec<String>,
}

impl Runtime for Transcript {
    fn emit(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Session(id) => self
                .sink
                .change(|db, thread, _| db.save_session(&thread.thread_id, &id))
                .map_err(|_| Interrupted.into()),
            Event::Text(text) => self.append(None, None, &text),
            Event::Codex(id, phase, text) => self.codex(id, phase, &text),
            Event::Entry(id, kind) => {
                ensure!(
                    !self
                        .sink
                        .provider
                        .contains_credential_in(&serde_json::to_value(&kind)?),
                    "Private activity"
                );
                if let EntryContent::Tool {
                    output: Some(text), ..
                } = &kind
                {
                    self.reserve(text.len())?;
                }
                self.sink
                    .boundary(|db, thread| interaction::append(db, thread, id, kind))
                    .map_err(|_| Interrupted.into())
            }
            Event::Steered { id, prompt } => self.steered(&id, prompt),
        }
    }

    fn approve(&self, action: Value) -> BoxFuture<'static, Result<bool>> {
        // Codex and Claude must use typed host tools. A raw provider request
        // cannot substitute a different operation for a reviewed action.
        if !(matches!(self.sink.provider, Provider::Fake)
            || (matches!(self.sink.provider, Provider::OpenCode(_))
                && self.sink.thread.access == Access::Edit))
        {
            return Box::pin(async { Ok(false) });
        }
        Box::pin(self.sink.clone().approve(action))
    }

    fn visible_path(&self, path: &str, directory: bool) -> bool {
        self.sink
            .checkout()
            .is_ok_and(|checkout| checkout.visible_path(path, directory))
    }

    fn project(&self, tool: ProjectTool) -> BoxFuture<'static, Result<ProjectResult>> {
        Box::pin(self.sink.clone().project_tool(tool))
    }

    fn ask(
        &self,
        fields: Vec<QuestionField>,
        wait_ms: Option<u64>,
    ) -> BoxFuture<'static, Result<Option<Vec<QuestionAnswer>>>> {
        let sink = self.sink.clone();
        let provider = sink.provider.clone();
        Box::pin(async move { sink.ask(fields, wait_ms, &provider).await })
    }

    fn steering(&self) -> BoxStream<'static, Result<Delivery>> {
        let inbox = queue::Inbox::new(&self.sink.app, &self.sink.thread);
        Box::pin(stream::unfold(inbox, |mut inbox| async move {
            Some((inbox.next().await, inbox))
        }))
    }
}

impl Transcript {
    pub(super) fn new(sink: Sink) -> Self {
        Self {
            sink,
            authority: None,
            source: None,
            codex: HashMap::new(),
            bytes: 0,
        }
    }

    pub(super) fn authorize(&mut self) -> Result<()> {
        let db = self.sink.app.lock().map_err(|_| Interrupted)?;
        self.authority = Some(self.check(&db)?);
        Ok(())
    }

    fn check(&self, db: &Db) -> Result<u64> {
        let version = self.sink.app.authority();
        if self.sink.app.shutdown.is_cancelled() {
            return Err(Interrupted.into());
        }
        if self.authority != Some(version) {
            self.sink.output(db).map_err(|_| Interrupted)?;
        }
        Ok(version)
    }

    fn steered(&mut self, id: &str, prompt: Option<String>) -> Result<()> {
        if let Some(prompt) = prompt {
            self.reserve(prompt.len())?;
            self.sink
                .boundary(|db, thread| queue::resolve(db, thread, id, Some(prompt)))
                .map_err(|_| Interrupted)?;
        } else {
            self.sink
                .change(|db, thread, _| queue::resolve(db, thread, id, None))
                .map_err(|_| Interrupted)?;
        }
        Ok(())
    }

    fn reserve(&mut self, bytes: usize) -> Result<()> {
        ensure!(
            bytes <= EVENT_BYTES && self.bytes + bytes <= TURN_BYTES,
            "Turn output limit"
        );
        self.bytes += bytes;
        Ok(())
    }

    fn codex(&mut self, id: u64, phase: Option<MessagePhase>, text: &str) -> Result<()> {
        let parts = self.codex.entry(id).or_default();
        let update = phase.is_some() && phase != parts.phase && !parts.ids.is_empty();
        let phase = phase.or(parts.phase);
        parts.phase = phase;
        self.append(Some(id), phase, text)?;
        if update && let Some(parts) = self.codex.get(&id) {
            // Codex can supply the phase only at completion. Correct every
            // split piece, even across intervening tool calls.
            self.sink
                .boundary(|db, _| {
                    let mut entries = Vec::new();
                    for key in &parts.ids {
                        let mut entry = db.get(kinds::ENTRY, key)?;
                        if let EntryContent::Message(message) = &mut entry.kind {
                            message.phase = phase;
                            entries.push(entry);
                        }
                    }
                    interaction::save_entries(db, &entries)
                })
                .map_err(|_| Interrupted)?;
        }
        Ok(())
    }

    fn append(
        &mut self,
        source: Option<u64>,
        phase: Option<MessagePhase>,
        text: &str,
    ) -> Result<()> {
        self.reserve(text.len())?;
        for part in messages(text) {
            let app = &self.sink.app;
            let thread = &self.sink.thread;
            // Answers and dismissals can close the live message while the
            // adapter is waiting. Inspect the tail under the profile lock.
            let db = app.lock().map_err(|_| Interrupted)?;
            self.authority = Some(self.check(&db)?);
            let tail = app.live.tail(&thread.turn_id);
            let position = match tail {
                Some((position, len))
                    if self.source == source && len + part.len() <= MERGE_BYTES =>
                {
                    position
                }
                _ => {
                    if tail.is_some() {
                        let tx = db.transaction()?;
                        app.live.save(&db, &thread.turn_id)?;
                        tx.commit()?;
                        app.live.forget(&thread.turn_id);
                    }
                    db.next_position(&thread.turn_id)?
                }
            };
            if let Some(key) = app.append_text(thread, position, phase, part)
                && let Some(id) = source
            {
                self.codex.entry(id).or_default().ids.push(key);
            }
            self.source = source;
        }
        Ok(())
    }
}

fn messages(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let (part, rest) = text.split_at(text.floor_char_boundary(MERGE_BYTES));
        text = rest;
        Some(part)
    })
}
