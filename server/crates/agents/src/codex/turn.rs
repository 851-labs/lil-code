//! One turn's event loop. Drain pre-ack messages first, then prioritize
//! provider notifications over local decisions and new steering instructions.
mod failure;
mod items;
mod project;

use super::{Peer, Task, check_account, id, native_codex, requests::Requests};
use crate::Delivery;
use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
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
    let mut project = project::Project::default();
    let mut items = Items::default();
    let mut inbox = io.output.steering().fuse();
    let mut steering = None;
    let mut reported_error = None;

    loop {
        let frame = if let Some(queued) = early.pop_front() {
            queued
        } else if let Some(frame) = requests.while_pending(io, &task.cwd).await? {
            frame
        } else {
            tokio::select! {
                biased;
                incoming = io.recv() => incoming?,
                Some(delivery) = inbox.next(), if steering.is_none() => {
                    steering = steer(io, task, thread, turn, delivery?).await?;
                    continue;
                }
            }
        };
        if task.provider.native() {
            native_codex::validate_frame(&frame, true, task.provider.project())?;
        }
        check_account(&frame, true)?;
        if frame.get("method").is_none()
            && let Some(delivery) = steering.take()
        {
            let accepted = steering_result(&frame, &delivery, thread, turn)?;
            io.event(delivery.resolved(accepted)).await?;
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
        if task.provider.project() && project.handle(io, &frame, current, &mut early).await? {
            continue;
        }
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
                failure::outcome(&p["turn"], reported_error)?;
                return project.finish();
            }
            _ if p["turnId"] != turn => continue,
            "error" => reported_error = failure::reported(p),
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
    if task.provider.contains_credential(&delivery.prompt) {
        io.event(delivery.resolved(false)).await?;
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
