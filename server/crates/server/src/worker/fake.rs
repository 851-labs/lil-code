//! Deterministic local agent for exercising the same transcript, approval,
//! question and steering paths as the external adapters.

use super::{Event, Transcript};
use crate::threads::interaction::Tools;
use anyhow::Result;
use lil_code_protocol::{
    InteractionEvent, PlanStatus, PlanStep, QuestionField, QuestionOption, ToolKind, ToolOutcome,
    ToolProgress,
};
use serde_json::json;
use std::time::Duration;
use tokio::time::sleep;

pub(super) async fn run(prompt: &str, mut output: Transcript) -> Result<()> {
    match prompt {
        "wait" => {
            output.emit(Event::Text("waiting".into()))?;
            let delivery = output.inbox().next().await?;
            output.steered(&delivery, true)?;
            output.emit(Event::Text(delivery.prompt))
        }
        "question" => question(&mut output).await,
        "ask" => approval(&mut output).await,
        "crash" => anyhow::bail!("simulated loss"),
        _ => echo(prompt, &mut output).await,
    }
}

async fn echo(prompt: &str, output: &mut Transcript) -> Result<()> {
    let mut chars = prompt.chars();
    let first = chars
        .by_ref()
        .take(prompt.chars().count().div_ceil(2))
        .collect();
    output.emit(Event::Text(first))?;
    let mut inbox = output.inbox();
    tokio::select! {
        delivery = inbox.next() => {
            let delivery = delivery?;
            output.steered(&delivery, true)?;
            output.emit(Event::Text(delivery.prompt))
        }
        _ = sleep(Duration::from_millis(65)) => output.emit(Event::Text(chars.collect())),
    }
}

async fn approval(output: &mut Transcript) -> Result<()> {
    let action = json!({"kind":"demo","description":"Record a simulated tool result"});
    let allowed = output.sink.clone().approve(action).await?;
    let result = if allowed { "approved" } else { "denied" };
    output.emit(Event::Tool(result.into()))?;
    output.emit(Event::Text("Done.".into()))
}

async fn question(output: &mut Transcript) -> Result<()> {
    let sink = &output.sink;
    let plan = |status| InteractionEvent::PlanUpdated {
        explanation: None,
        steps: vec![PlanStep {
            step: "Prepare a summary".into(),
            status,
        }],
    };
    sink.activity(plan(PlanStatus::InProgress))?;
    let mut tools = Tools::default();
    tools.start(sink, "demo", ToolKind::Read)?;
    tools.update(sink, "demo", ToolProgress::Working)?;
    let answer = sink
        .clone()
        .ask(vec![summary_format()], None, Default::default())
        .await?;
    tools.end(sink, "demo", ToolOutcome::Completed)?;
    sink.activity(plan(PlanStatus::Completed))?;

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
