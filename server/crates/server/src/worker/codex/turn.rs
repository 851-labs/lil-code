//! One turn's event loop. Drain pre-ack messages first, then prioritize
//! provider notifications over local decisions and new steering instructions.
mod items;

use super::{Peer, Task, id, native_codex, requests::Requests};
use crate::{threads::queue::Delivery, worker::Interrupted};
use anyhow::{Context, Result, bail, ensure};
use items::Items;
use serde_json::{Value, json};
use std::collections::VecDeque;

pub(super) async fn consume(
    io: &mut Peer,
    task: &Task,
    thread: &str,
    turn: &str,
    mut early: VecDeque<Value>,
) -> Result<()> {
    let mut requests = Requests::default();
    let mut items = Items::default();
    let mut inbox = io.output.inbox();
    let mut steering = None;

    loop {
        let frame = if let Some(queued) = early.pop_front() {
            queued
        } else if let Some(frame) = requests.while_pending(io, &task.cwd).await? {
            frame
        } else {
            tokio::select! {
                biased;
                incoming = io.recv() => incoming?,
                delivery = inbox.next(), if steering.is_none() => {
                    steering = steer(io, task, thread, turn, delivery?).await?;
                    continue;
                }
            }
        };
        if task.provider.native() {
            native_codex::validate_frame(&frame, true)?;
        }
        if frame.get("method").is_none()
            && let Some(delivery) = steering.take()
        {
            let accepted = steering_result(&frame, &delivery, thread, turn)?;
            io.output.steered(&delivery, accepted)?;
            continue;
        }
        let method = frame["method"].as_str().context("Expected Codex method")?;
        ensure!(
            frame.get("result").is_none() && frame.get("error").is_none(),
            "Ambiguous Codex message"
        );
        let p = &frame["params"];
        let ours = p["threadId"] == thread;
        let current = ours && p["turnId"] == turn;
        // Even a callback for another thread needs a negative reply.
        let is_request = requests.handle(io, task, &frame, method, current).await?;
        if is_request || !ours {
            continue;
        }
        match method {
            "thread/closed" => bail!("Codex thread closed"),
            "serverRequest/resolved" => requests.resolved(&p["requestId"]),
            "turn/completed" => {
                if id(&p["turn"]["id"])? != turn {
                    continue;
                }
                return match p["turn"]["status"].as_str() {
                    Some("completed") => Ok(()),
                    Some("interrupted") => Err(Interrupted.into()),
                    _ => bail!("Codex turn failed or ended unexpectedly"),
                };
            }
            _ if p["turnId"] != turn => continue,
            "item/started" => {
                items.start(io, &p["item"])?;
                if task.edit {
                    requests.remember(&p["item"])?;
                }
            }
            _ => items.update(io, method, p).await?,
        }
    }
}

async fn steer(
    io: &mut Peer,
    task: &Task,
    thread: &str,
    turn: &str,
    delivery: Delivery,
) -> Result<Option<Delivery>> {
    let key = task.provider.redaction_key();
    if !key.is_empty() && delivery.prompt.contains(key) {
        io.output.steered(&delivery, false)?;
        return Ok(None);
    }
    io.send(json!({
        "id": delivery.id,
        "method": "turn/steer",
        "params": {
            "threadId": thread,
            "expectedTurnId": turn,
            "input": [{"type": "text", "text": delivery.prompt}]
        }
    }))
    .await?;
    Ok(Some(delivery))
}

fn steering_result(frame: &Value, delivery: &Delivery, thread: &str, turn: &str) -> Result<bool> {
    ensure!(
        frame["id"] == delivery.id && frame.get("error").is_some() != frame.get("result").is_some(),
        "Unexpected steering response"
    );
    let accepted = frame.get("error").is_none();
    if accepted {
        let result = &frame["result"];
        ensure!(
            result["turnId"] == turn && result.get("threadId").is_none_or(|v| v == thread),
            "Wrong steering target"
        );
    }

    Ok(accepted)
}
