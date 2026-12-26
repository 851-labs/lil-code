//! Deterministic local agent for exercising the same transcript, approval,
//! question and steering paths as the external adapters.

use super::{Delivery, Event, Runtime};
use crate::uid;
use anyhow::{Context, Result};
use futures_util::StreamExt;
use miso_protocol::{
    CompactionState, EntryContent, PlanStatus, PlanStep, QuestionField, QuestionOption, ToolCall,
    ToolState,
};
use serde_json::json;
use std::time::Duration;
use tokio::time::sleep;

pub(super) async fn run(prompt: &str, output: &mut dyn Runtime) -> Result<()> {
    match prompt {
        "wait" => {
            output.emit(Event::Text("waiting".into()))?;
            let delivery = output
                .steering()
                .next()
                .await
                .context("Steering unavailable")??;
            steer(output, delivery)
        }
        "question" | "entries" => question(output, prompt == "entries").await,
        "ask" => approval(output).await,
        "crash" => anyhow::bail!("simulated loss"),
        _ => match Reply::parse(prompt) {
            Some(reply) => reply.send(output).await,
            None => echo(prompt, output).await,
        },
    }
}

// stream <total bytes> <bytes per piece> <delay ms> [fail]
// Equal sizes produce one piece, including pieces larger than an SSE frame.
struct Reply {
    total: usize,
    piece: usize,
    delay: Duration,
    fail: bool,
}

impl Reply {
    fn parse(prompt: &str) -> Option<Self> {
        let mut fields = prompt.strip_prefix("stream ")?.split_ascii_whitespace();
        let mut number = || {
            let field = fields.next()?;
            field.bytes().all(|b| b.is_ascii_digit()).then_some(())?;
            field.parse::<usize>().ok()
        };
        let total = number()?;
        let piece = number()?;
        let delay = number()?;
        let fail = match fields.next() {
            None => false,
            Some("fail") if total > 1 => true,
            _ => return None,
        };
        // Stay within the turn and message limits. Also bound the work for
        // tiny pieces and the time a scripted turn can occupy a worker.
        if fields.next().is_some()
            || !(1..=2 * 1024 * 1024).contains(&total)
            || !(1..=32 * 1024).contains(&piece)
            || delay > 5000
        {
            return None;
        }
        let pieces = total.div_ceil(piece);
        if pieces > 8192 || (pieces - 1) * delay > 60_000 {
            return None;
        }
        Some(Self {
            total,
            piece,
            delay: Duration::from_millis(delay as u64),
            fail,
        })
    }

    async fn send(self, output: &mut dyn Runtime) -> Result<()> {
        let end = if self.fail {
            self.total / 2
        } else {
            self.total
        };
        for offset in (0..end).step_by(self.piece) {
            if offset != 0 {
                // Let the worker's cancellation select run even in a burst.
                if self.delay.is_zero() {
                    tokio::task::yield_now().await;
                } else {
                    sleep(self.delay).await;
                }
            }
            let size = self.piece.min(end - offset);
            output.emit(Event::Text(piece_text(offset, size)))?;
        }
        if self.fail {
            anyhow::bail!("simulated loss");
        }
        Ok(())
    }
}

fn piece_text(offset: usize, size: usize) -> String {
    // Exercise JSON escaping as well as UTF-8 byte offsets on the wire.
    let pattern = format!("é🍣\"\\\n{offset} ");
    let mut text = pattern.repeat(size.div_ceil(pattern.len()));
    text.truncate(text.floor_char_boundary(size));
    while text.len() < size {
        text.push('.');
    }
    text
}

async fn echo(prompt: &str, output: &mut dyn Runtime) -> Result<()> {
    let mut chars = prompt.chars();
    let first = chars
        .by_ref()
        .take(prompt.chars().count().div_ceil(2))
        .collect();
    output.emit(Event::Text(first))?;
    let mut inbox = output.steering();
    tokio::select! {
        Some(delivery) = inbox.next() => steer(output, delivery?),
        _ = sleep(Duration::from_millis(65)) => output.emit(Event::Text(chars.collect())),
    }
}

fn steer(output: &mut dyn Runtime, delivery: Delivery) -> Result<()> {
    let prompt = delivery.prompt.clone();
    output.emit(delivery.resolved(true))?;
    output.emit(Event::Text(prompt))
}

async fn approval(output: &mut dyn Runtime) -> Result<()> {
    let action = json!({"kind":"demo","description":"Record a simulated tool result"});
    let allowed = output.approve(action).await?;
    let result = if allowed { "approved" } else { "denied" };
    output.emit(Event::Entry(
        uid(),
        EntryContent::Tool {
            state: if allowed {
                ToolState::Completed
            } else {
                ToolState::Declined
            },
            call: ToolCall::Other,
            output: Some(result.into()),
        },
    ))?;
    output.emit(Event::Text("Done.".into()))
}

async fn question(output: &mut dyn Runtime, all: bool) -> Result<()> {
    let plan_id = uid();
    let plan = |status| EntryContent::Plan {
        explanation: None,
        steps: vec![PlanStep {
            step: "Prepare a summary".into(),
            status,
        }],
    };
    output.emit(Event::Entry(plan_id.clone(), plan(PlanStatus::InProgress)))?;
    if all {
        output.emit(Event::Text("Checking.".into()))?;
    }
    let tool_id = uid();
    let tool = |state, output| EntryContent::Tool {
        state,
        call: ToolCall::Read {
            path: Some("sample".into()),
        },
        output,
    };
    output.emit(Event::Entry(
        tool_id.clone(),
        tool(ToolState::Running, None),
    ))?;
    let compact_id = uid();
    if all {
        output.emit(Event::Entry(
            compact_id.clone(),
            EntryContent::Compaction {
                state: CompactionState::Running,
            },
        ))?;
    }
    let answer = output.ask(vec![summary_format()], None).await?;
    output.emit(Event::Entry(
        tool_id,
        tool(ToolState::Completed, Some("Read sample".into())),
    ))?;
    if all {
        output.emit(Event::Entry(
            compact_id,
            EntryContent::Compaction {
                state: CompactionState::Completed,
            },
        ))?;
    }
    output.emit(Event::Entry(plan_id, plan(PlanStatus::Completed)))?;

    let reply = match answer.as_deref().and_then(|answers| answers.first()) {
        Some(answer) => format!("{} summary.", answer.value),
        None => "No answer.".into(),
    };
    output.emit(Event::Text(reply))
}

fn summary_format() -> QuestionField {
    QuestionField {
        field_id: "1".into(),
        header: "Summary".into(),
        question: "Which format should I use?".into(),
        options: ["Brief", "Detailed"]
            .into_iter()
            .map(|label| QuestionOption {
                label: label.into(),
                description: format!("{label} summary"),
            })
            .collect(),
        allow_text: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{Reply, piece_text};

    #[test]
    fn invalid_stream_requests_are_ordinary_prompts() {
        for prompt in [
            "stream 8 4",
            "stream 8 4 -1",
            "stream 8 4 5 typo",
            "stream 8 4 5 fail twice",
            "stream 0 1 0",
            "stream 8 0 0",
            "stream 2097153 1024 0",
            "stream 40000 32769 0",
            "stream 100000 1 0",
            "stream 1000 10 5000",
            "stream 8 4 9999999999999999999999999",
        ] {
            assert!(Reply::parse(prompt).is_none(), "{prompt}");
        }
    }

    #[test]
    fn pieces_fit_even_when_the_last_character_would_overflow() {
        for size in 1..=60 {
            let text = piece_text(60, size);
            assert_eq!(text.len(), size);
            assert_eq!(text, piece_text(60, size));
            assert_eq!(text.contains('🍣'), size >= 6);
        }
    }
}
