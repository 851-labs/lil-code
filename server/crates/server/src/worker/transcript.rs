//! Durable, ordered transcript items. The initial user prompt has position
//! one. An accepted steering prompt starts a new assistant text boundary.

use super::{Interrupted, Sink};
use crate::{threads::queue, uid};
use anyhow::{Context, Result, ensure};
use lil_code_protocol::Item;

const TURN_BYTES: usize = 2 * 1024 * 1024;
const MAX_POSITION: u64 = 4096;
const EVENT_BYTES: usize = 256 * 1024;
const MERGE_BYTES: usize = 32 * 1024;

pub(super) enum Event {
    Text(String),
    Tool(String),
    Session(String),
}

pub(super) struct Transcript {
    pub(super) sink: Sink,
    pub(super) tail: Option<Item>,
    pub(super) position: u64,
    pub(super) bytes: usize,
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

    pub(super) fn inbox(&self) -> queue::Inbox {
        queue::Inbox::new(&self.sink.app, &self.sink.thread)
    }

    pub(super) fn steered(&mut self, delivery: &queue::Delivery, accepted: bool) -> Result<()> {
        let position = self.position + 1;
        if accepted {
            self.bytes += delivery.prompt.len();
            ensure!(
                self.bytes <= TURN_BYTES && position <= MAX_POSITION,
                "Turn output limit"
            );
        }
        self.sink
            .change(|db, thread, _| delivery.resolve(db, thread, accepted, position))
            .map_err(|_| Interrupted)?;
        if accepted {
            self.position = position;
            self.tail = None;
        }
        Ok(())
    }

    pub(super) fn emit(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Session(id) => self
                .sink
                .change(|db, thread, _| db.remember("session", &thread.thread_id, &id))
                .map_err(|_| Interrupted.into()),
            Event::Text(text) => self.append("assistant", text),
            Event::Tool(text) => self.append("tool", text),
        }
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
