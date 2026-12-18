//! Deterministic local agent for exercising the same transcript, approval,
//! question and steering paths as the external adapters.

use super::{Delivery, Event, Runtime};
use crate::tools::Tools;
use anyhow::{Context, Result};
use futures_util::StreamExt;
use lil_code_protocol::{
    InteractionEvent, PlanStatus, PlanStep, QuestionField, QuestionOption, ToolKind, ToolOutcome,
    ToolProgress,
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
        "question" => question(output).await,
        "ask" => approval(output).await,
        "crash" => anyhow::bail!("simulated loss"),
        _ => echo(prompt, output).await,
    }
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
    output.emit(Event::Tool(result.into()))?;
    output.emit(Event::Text("Done.".into()))
}

async fn question(output: &mut dyn Runtime) -> Result<()> {
    let plan = |status| InteractionEvent::PlanUpdated {
        explanation: None,
        steps: vec![PlanStep {
            step: "Prepare a summary".into(),
            status,
        }],
    };
    output.emit(Event::Activity(plan(PlanStatus::InProgress)))?;
    let mut tools = Tools::default();
    tools.start(output, "demo", ToolKind::Read)?;
    tools.update(output, "demo", ToolProgress::Working)?;
    let answer = output.ask(vec![summary_format()], None).await?;
    tools.end(output, "demo", ToolOutcome::Completed)?;
    output.emit(Event::Activity(plan(PlanStatus::Completed)))?;

    let reply = match answer.as_deref().and_then(|answers| answers.first()) {
        Some(answer) => format!("{} summary.", answer.value),
        None => "No answer.".into(),
    };
    output.emit(Event::Tool("Read sample".into()))?;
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
