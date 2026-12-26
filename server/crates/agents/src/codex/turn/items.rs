//! Match streamed fragments to their final text without publishing native IDs.
use super::super::{MAX_PENDING, id};
use crate::{Event, Peer, uid};
use anyhow::{Context, Result, ensure};
use miso_protocol::{CompactionState, EntryContent, MessagePhase};
use serde_json::Value;
use std::collections::HashMap;

struct Message {
    number: u64,
    phase: Option<MessagePhase>,
    seen: String,
}

#[derive(Default)]
pub(super) struct Items {
    messages: HashMap<String, Message>,
    next: u64,
    buffered: usize,
    compactions: HashMap<String, String>,
    compacted: bool,
}

fn phase(item: &Value) -> Option<MessagePhase> {
    match item["phase"].as_str() {
        Some("commentary" | "partial_answer") => Some(MessagePhase::Progress),
        Some("final_answer") => Some(MessagePhase::Answer),
        _ => None,
    }
}

impl Items {
    fn message(&mut self, key: &str) -> Result<&mut Message> {
        ensure!(
            self.messages.len() < 512 || self.messages.contains_key(key),
            "Too many active Codex messages"
        );
        Ok(self.messages.entry(key.to_owned()).or_insert_with(|| {
            self.next += 1;
            Message {
                number: self.next,
                phase: None,
                seen: String::new(),
            }
        }))
    }

    pub(super) async fn update(&mut self, io: &mut Peer, method: &str, p: &Value) -> Result<()> {
        let item = &p["item"];
        match method {
            "turn/plan/updated" => {
                io.plan(
                    serde_json::from_value(p["explanation"].clone())?,
                    serde_json::from_value(p["plan"].clone())?,
                )?;
            }
            "item/agentMessage/delta" => self.delta(io, p).await?,
            "item/started" if item["type"] == "agentMessage" => {
                self.message(id(&item["id"])?)?.phase = phase(item);
            }
            "item/completed" if item["type"] == "agentMessage" => self.complete(io, item).await?,
            "item/started" | "item/completed" if item["type"] == "contextCompaction" => {
                let key = id(&item["id"])?;
                let (entry, state) = if method == "item/started" {
                    let entry = uid();
                    ensure!(
                        self.compactions.len() < 512
                            && self.compactions.insert(key.into(), entry.clone()).is_none(),
                        "Invalid compaction"
                    );
                    (entry, CompactionState::Running)
                } else {
                    self.compacted = true;
                    (
                        self.compactions.remove(key).unwrap_or_else(uid),
                        CompactionState::Completed,
                    )
                };
                io.output
                    .emit(Event::Entry(entry, EntryContent::Compaction { state }))?;
            }
            // Older servers may send only this deprecated notification.
            "thread/compacted" if self.compactions.is_empty() && !self.compacted => {
                io.output.emit(Event::Entry(
                    uid(),
                    EntryContent::Compaction {
                        state: CompactionState::Completed,
                    },
                ))?;
            }
            _ => {}
        }
        Ok(())
    }

    async fn delta(&mut self, io: &mut Peer, p: &Value) -> Result<()> {
        let delta = p["delta"].as_str().context("Invalid text delta")?;
        if !delta.is_empty() {
            self.buffered += delta.len();
            ensure!(self.buffered <= MAX_PENDING, "Codex item backlog exceeded");
            let message = self.message(id(&p["itemId"])?)?;
            message.seen.push_str(delta);
            io.event(Event::Codex(
                message.number,
                message.phase,
                delta.to_owned(),
            ))
            .await?;
        }
        Ok(())
    }

    async fn complete(&mut self, io: &mut Peer, item: &Value) -> Result<()> {
        let key = id(&item["id"])?;
        let message = self.message(key)?;
        let final_text = item["text"].as_str().context("Invalid agent message")?;
        let tail = final_text
            .strip_prefix(&message.seen)
            .context("Codex revised emitted text")?;
        let phase = phase(item).or(message.phase);
        if !tail.is_empty() || phase != message.phase {
            io.event(Event::Codex(message.number, phase, tail.to_owned()))
                .await?;
        }
        let size = message.seen.len();
        self.buffered -= size;
        self.messages.remove(key);
        Ok(())
    }
}
