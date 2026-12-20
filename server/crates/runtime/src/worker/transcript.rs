//! Durable, ordered transcript items. The initial user prompt has position
//! one. An accepted steering prompt starts a new assistant text boundary.

use super::{Interrupted, Provider, Sink};
use crate::{threads::queue, uid};
use anyhow::{Context, Result, ensure};
use futures_util::{
    future::BoxFuture,
    stream::{self, BoxStream},
};
use lil_code_agents::{Delivery, Event, ProjectResult, ProjectTool, Runtime};
use lil_code_protocol::{Access, Item, QuestionAnswer, QuestionField};
use serde_json::Value;

const TURN_BYTES: usize = 2 * 1024 * 1024;
const MAX_POSITION: u64 = 4096;
const EVENT_BYTES: usize = 256 * 1024;
const MERGE_BYTES: usize = 32 * 1024;

pub(super) struct Transcript {
    sink: Sink,
    tail: Option<Item>,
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
            Event::Text(text) => self.append("assistant", text),
            Event::Tool(text) => self.append("tool", text),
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
            tail: None,
            position: 1,
            bytes: 0,
        }
    }

    fn steered(&mut self, id: &str, prompt: Option<String>) -> Result<()> {
        let position = self.position + 1;
        let accepted = prompt.is_some();
        if let Some(prompt) = &prompt {
            self.bytes += prompt.len();
            ensure!(
                self.bytes <= TURN_BYTES && position <= MAX_POSITION,
                "Turn output limit"
            );
        }
        self.sink
            .change(|db, thread, _| queue::resolve(db, thread, id, prompt, position))
            .map_err(|_| Interrupted)?;
        if accepted {
            self.position = position;
            self.tail = None;
        }
        Ok(())
    }

    fn append(&mut self, role: &str, text: String) -> Result<()> {
        self.bytes += text.len();
        ensure!(
            self.bytes <= TURN_BYTES && self.position < MAX_POSITION && text.len() <= EVENT_BYTES,
            "Turn output limit"
        );
        let merge = role == "assistant"
            && self.tail.as_ref().is_some_and(|item| {
                item.role == role && item.text.len() + text.len() <= MERGE_BYTES
            });
        if !merge {
            self.start_item(role);
        }
        let item = self.tail.as_mut().context("Missing item")?;
        item.text.push_str(&text);
        self.sink
            .change(|db, _, _| db.put("item", &item.item_id, item))
            .map_err(|_| Interrupted.into())
    }

    fn start_item(&mut self, role: &str) {
        let thread = &self.sink.thread;
        self.position += 1;
        self.tail = Some(Item {
            thread_id: thread.thread_id.clone(),
            owner_id: thread.owner_id.clone(),
            turn_id: thread.turn_id.clone(),
            item_id: uid(),
            position: self.position,
            role: role.into(),
            text: String::new(),
            attachments: Vec::new(),
        });
    }
}
