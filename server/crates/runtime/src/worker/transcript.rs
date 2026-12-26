//! Ordered transcript items. The initial user prompt has position
//! one. An accepted steering prompt starts a new assistant text boundary.

use super::{Interrupted, Provider, Sink};
use crate::{db::Db, threads::queue, uid};
use anyhow::{Result, ensure};
use futures_util::{
    future::BoxFuture,
    stream::{self, BoxStream},
};
use miso_agents::{Delivery, Event, ProjectResult, ProjectTool, Runtime};
use miso_protocol::{Access, Item, QuestionAnswer, QuestionField};
use miso_store::kinds;
use serde_json::Value;

const TURN_BYTES: usize = 2 * 1024 * 1024;
const MAX_POSITION: u64 = 4096;
const EVENT_BYTES: usize = 256 * 1024;
const MERGE_BYTES: usize = 32 * 1024;

pub(super) struct Transcript {
    sink: Sink,
    authority: Option<u64>,
    tail_bytes: usize,
    position: u64,
    bytes: usize,
}

impl Runtime for Transcript {
    fn emit(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Session(id) => self
                .sink
                .change(|db, thread, _| db.save_session(&thread.thread_id, &id))
                .map_err(|_| Interrupted.into()),
            Event::Text(text) => self.append(&text),
            Event::Tool(text) => self.tool(text),
            Event::Activity(event) => self.sink.activity(event),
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
            tail_bytes: 0,
            position: 1,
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
        let position = self.position + 1;
        if let Some(prompt) = prompt {
            self.reserve(prompt.len(), 1)?;
            self.sink
                .boundary(|db, thread| queue::resolve(db, thread, id, Some(prompt), position))
                .map_err(|_| Interrupted)?;
            self.position = position;
            self.tail_bytes = 0;
        } else {
            self.sink
                .change(|db, thread, _| queue::resolve(db, thread, id, None, position))
                .map_err(|_| Interrupted)?;
        }
        Ok(())
    }

    fn reserve(&mut self, bytes: usize, positions: u64) -> Result<()> {
        ensure!(
            bytes <= EVENT_BYTES
                && self.bytes + bytes <= TURN_BYTES
                && self.position < MAX_POSITION
                && self.position + positions <= MAX_POSITION,
            "Turn output limit"
        );
        self.bytes += bytes;
        Ok(())
    }

    fn tool(&mut self, text: String) -> Result<()> {
        self.reserve(text.len(), 1)?;
        let position = self.position + 1;
        self.sink
            .boundary(|db, thread| {
                let item = Item {
                    thread_id: thread.thread_id.clone(),
                    owner_id: thread.owner_id.clone(),
                    turn_id: thread.turn_id.clone(),
                    item_id: uid(),
                    position,
                    role: "tool".into(),
                    text,
                    attachments: Vec::new(),
                };
                db.put(kinds::ITEM, &item.item_id, &item)
            })
            .map_err(|_| Interrupted)?;
        self.position = position;
        self.tail_bytes = 0;
        Ok(())
    }

    fn append(&mut self, text: &str) -> Result<()> {
        ensure!(text.len() <= EVENT_BYTES, "Turn output limit");
        let merge = self.tail_bytes != 0 && self.tail_bytes + text.len() <= MERGE_BYTES;
        // Reserve all positions before accepting any part of a large event.
        let positions = if merge {
            0
        } else {
            messages(text).count() as u64
        };
        self.reserve(text.len(), positions)?;
        for part in messages(text) {
            if !merge {
                if self.tail_bytes != 0 {
                    self.sink.checkpoint(true).map_err(|_| Interrupted)?;
                }
                self.position += 1;
                self.tail_bytes = 0;
            }
            let app = &self.sink.app;
            // Use the profile mutex as a commit fence. Between authority
            // changes no database query or transaction is needed.
            let db = app.lock().map_err(|_| Interrupted)?;
            self.authority = Some(self.check(&db)?);
            app.append_text(&self.sink.thread, self.position, part);
            self.tail_bytes += part.len();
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
