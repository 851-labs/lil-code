//! One invocation of the user's own unmodified Claude Code CLI per turn.
//! No login material or native session is requested, imported or exported.

mod launch;
#[cfg(all(test, target_os = "macos"))]
mod replay_tests;
mod stream;
#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::{Context, Result, ensure};
use lil_code_protocol::{Item, Location, Status, Turn};
use serde_json::json;

use super::{Event, Interrupted, Task, Transcript};
pub(crate) use launch::status_command;

// Linux's native sign-in lives in a provider-managed file. Refresh exchanges
// replace the token, so a read-only mount could invalidate the host's login.
// Never mount or copy that file, or give a worker the user's configuration.
// https://code.claude.com/docs/en/authentication#credential-management
// https://code.claude.com/docs/en/env-vars (CLAUDE_CODE_OAUTH_REFRESH_TOKEN)
pub(crate) const NATIVE_LOGIN_SUPPORTED: bool = cfg!(target_os = "macos");

// Only this local marker is persisted, never a Claude session identifier.
// One stdin message per turn avoids billing or re-running old prompts.
const REPLAY: &str = "claude-replay-v1";
const MAX_HISTORY_TURNS: usize = 32;
const MAX_HISTORY_BYTES: usize = 96 * 1024;

pub(super) async fn run(task: Task, mut output: Transcript, base: &Path) -> Result<()> {
    ensure!(NATIVE_LOGIN_SUPPORTED, "sandbox_unavailable");
    ensure!(
        matches!(task.provider, super::Provider::ClaudeLogin),
        "reauth_required"
    );
    ensure!(
        !task.edit && matches!(output.sink.thread.location, Location::Local),
        "sandbox_unavailable"
    );
    ensure!(
        task.session.as_deref().is_none_or(|s| s == REPLAY),
        "resume_unavailable"
    );
    let app = &output.sink.app;
    let path = app
        .providers
        .claude
        .clone()
        .context("sandbox_unavailable")?;
    // Unit tests exercise account admission but every scripted invocation
    // must use the offline sandbox, regardless of the executable path.
    let network = app.providers.network && !cfg!(test);
    let prompt = replay_prompt(&output, &task.prompt)?;
    output.emit(Event::Session(REPLAY.into()))?;
    let scratch = launch::Scratch::new(base).context("sandbox_unavailable")?;
    let model = task.model.as_deref();
    launch::execute(
        &path,
        &scratch,
        network,
        model,
        task.effort,
        &prompt,
        |chunk| output.emit(Event::Text(chunk)),
    )
    .await
}

// Copied turns remain visible in branch history. Replay only the turns
// that ran on this branch, preserving the current turn as a separate prompt.
fn replay_prompt(output: &Transcript, prompt: &str) -> Result<String> {
    let app = &output.sink.app;
    let page = {
        let db = app.lock().map_err(|_| Interrupted)?;
        let (thread, current) = output.sink.current(&db).map_err(|_| Interrupted)?;
        let inherited = thread
            .origin
            .as_ref()
            .map_or(0, |origin| origin.inherited_turns);
        // Filter before paging so failed and interrupted attempts cannot
        // consume the slots reserved for completed conversation history.
        db.completed_history(&thread, inherited, current.number, MAX_HISTORY_TURNS)
            .map_err(|_| Interrupted)?
    };
    with_history(prompt, &page.turns, &page.items, page.before.is_some())
}

fn with_history(prompt: &str, turns: &[Turn], items: &[Item], more: bool) -> Result<String> {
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
