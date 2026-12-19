//! One invocation of the user's own unmodified Claude Code CLI per turn.
//! No login material or native session is requested, imported or exported.

mod launch;
mod project;
mod stream;
#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::{Context, Result, ensure};
use lil_code_protocol::{Item, Status, Turn};
use serde_json::json;

use super::{Event, Providers, Runtime, Task};
pub(crate) use launch::status_command;

/// Whether the platform supports a restricted Claude Code sign-in.
pub(crate) const NATIVE_LOGIN_SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "linux"));

// Only this local marker is persisted, never a Claude session identifier.
// One stdin message per turn avoids billing or re-running old prompts.
const REPLAY: &str = "claude-replay-v1";
const PROJECT_REPLAY: &str = "claude-project-replay-v1";
/// Maximum number of completed branch-local turns to read for a replay.
pub const MAX_HISTORY_TURNS: usize = 32;
const MAX_HISTORY_BYTES: usize = 96 * 1024;

pub(super) async fn run(
    providers: &Providers,
    task: Task,
    mut output: Box<dyn Runtime>,
    base: &Path,
) -> Result<()> {
    ensure!(NATIVE_LOGIN_SUPPORTED, "sandbox_unavailable");
    let replay = match task.provider {
        super::Provider::ClaudeLogin => REPLAY,
        super::Provider::ClaudeProject => PROJECT_REPLAY,
        _ => anyhow::bail!("reauth_required"),
    };
    ensure!(!task.edit, "sandbox_unavailable");
    ensure!(
        task.session.as_deref().is_none_or(|s| s == replay),
        "resume_unavailable"
    );
    let path = providers.claude.as_deref().context("sandbox_unavailable")?;
    let network = providers.network && !cfg!(test);
    output.emit(Event::Session(replay.into()))?;
    let scratch = launch::Scratch::new(base).context("sandbox_unavailable")?;
    let mut worker = launch::start(
        path,
        &scratch,
        network,
        task.model.as_deref(),
        task.effort,
        task.provider.project(),
    )
    .await?;
    if task.provider.project() {
        let mut io = crate::Peer::connect(&mut worker.child, output, &task)?;
        project::exchange(&mut io, &task.prompt).await?;
        // End stream-json input after the last result, before waiting for exit.
        drop(io);
        stream::wait(&mut worker.child).await
    } else {
        stream::exchange(&mut worker.child, &task.prompt, |chunk| {
            output.emit(Event::Text(chunk))
        })
        .await
    }
}

/// Package completed branch-local history in one bounded, text-only prompt.
/// The caller must supply turns in ascending order and flag any older pages.
pub fn with_history(prompt: &str, turns: &[Turn], items: &[Item], more: bool) -> Result<String> {
    let mut budget = MAX_HISTORY_BYTES;
    let mut history = Vec::new();
    let mut truncated = more;
    for turn in turns.iter().rev().filter(|t| t.status == Status::Completed) {
        let messages: Vec<_> = items
            .iter()
            .filter(|item| {
                item.turn_id == turn.turn_id && matches!(item.role.as_str(), "user" | "assistant")
            })
            .map(|item| json!({"role":item.role,"text":item.text}))
            .collect();
        let Some(left) = budget.checked_sub(serde_json::to_vec(&messages)?.len()) else {
            truncated = true;
            break;
        };
        budget = left;
        history.push(messages);
    }
    if history.is_empty() && !truncated {
        return Ok(prompt.to_owned());
    }
    history.reverse();
    let previous = json!({"truncated":truncated, "turns":history});
    Ok(format!(
        "Earlier conversation (JSON):\n{previous}\n\nCurrent request:\n{prompt}"
    ))
}
