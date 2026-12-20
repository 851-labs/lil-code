//! Normalize activity and emit each text byte once. A completed item may
//! contain the entire message, including all previously streamed deltas.
use super::super::{MAX_PENDING, id};
use crate::{Event, Peer};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Items {
    text: HashMap<String, String>,
    buffered: usize,
}

impl Items {
    pub(super) async fn update(&mut self, io: &mut Peer, method: &str, p: &Value) -> Result<()> {
        match method {
            "turn/plan/updated" => {
                io.plan(
                    serde_json::from_value(p["explanation"].clone())?,
                    serde_json::from_value(p["plan"].clone())?,
                )?;
            }
            "item/agentMessage/delta" => self.delta(io, p).await?,
            "item/completed" => self.complete(io, &p["item"]).await?,
            _ => {}
        }
        Ok(())
    }

    async fn delta(&mut self, io: &mut Peer, p: &Value) -> Result<()> {
        let delta = p["delta"].as_str().context("Invalid text delta")?;
        if !delta.is_empty() {
            ensure!(self.text.len() < 512, "Too many active Codex messages");
            self.buffered += delta.len();
            ensure!(self.buffered <= MAX_PENDING, "Codex item backlog exceeded");
            self.text
                .entry(id(&p["itemId"])?.to_owned())
                .or_default()
                .push_str(delta);
            io.event(Event::Text(delta.to_owned())).await?;
        }

        Ok(())
    }

    async fn complete(&mut self, io: &mut Peer, item: &Value) -> Result<()> {
        if item["type"] == "agentMessage" {
            let seen = self.text.remove(id(&item["id"])?).unwrap_or_default();
            self.buffered -= seen.len();
            let final_text = item["text"].as_str().context("Invalid agent message")?;
            let tail = final_text
                .strip_prefix(&seen)
                .context("Codex revised emitted text")?;
            if !tail.is_empty() {
                io.event(Event::Text(tail.to_owned())).await?;
            }
        }
        Ok(())
    }
}
