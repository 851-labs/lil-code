//! A restricted Claude Code stream belongs to one compatible conversation.
//! Never import login material or persist a native session.

mod launch;
mod project;
mod stream;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use lil_code_protocol::{Access, Item, ReasoningEffort, Status, Turn};
use serde_json::json;

use super::{Event, Peer, Provider, Providers, Runtime, Task, peer::Pipes};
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

fn replay(task: &Task) -> Result<&'static str> {
    ensure!(NATIVE_LOGIN_SUPPORTED, "sandbox_unavailable");
    let marker = match task.provider {
        Provider::ClaudeLogin if task.access == Access::None => REPLAY,
        Provider::ClaudeProject if task.project() => PROJECT_REPLAY,
        Provider::ClaudeLogin | Provider::ClaudeProject => anyhow::bail!("sandbox_unavailable"),
        _ => anyhow::bail!("reauth_required"),
    };
    ensure!(
        task.session.as_deref().is_none_or(|s| s == marker),
        "resume_unavailable"
    );
    Ok(marker)
}

pub(super) struct Session {
    worker: Option<launch::Worker>,
    pipes: Option<Pipes>,
    scratch: launch::Scratch,
    executable: PathBuf,
    network: bool,
    id: String,
    access: Access,
    model: Option<String>,
    effort: Option<ReasoningEffort>,
    project: Option<project::Connection>,
}

impl Session {
    pub(super) async fn start(providers: &Providers, task: &Task, home: &Path) -> Result<Self> {
        replay(task)?;
        let executable = providers.claude.as_deref().context("sandbox_unavailable")?;
        let network = providers.network && !cfg!(test);
        let scratch = launch::Scratch::new(home).context("sandbox_unavailable")?;
        let id = crate::uid();
        let worker = launch::start(
            executable,
            &scratch,
            network,
            task.model.as_deref(),
            task.effort,
            task.access,
            Some(&id),
        )
        .await?;
        Ok(Self {
            worker: Some(worker),
            pipes: None,
            scratch,
            executable: executable.to_owned(),
            network,
            id,
            access: task.access,
            model: task.model.clone(),
            effort: task.effort,
            project: task.project().then(project::Connection::default),
        })
    }

    pub(super) async fn turn(&mut self, task: &Task, output: Box<dyn Runtime>) -> Result<()> {
        // The future owns the child until the entire reply has been accepted.
        // A failed or cancelled turn can never return its stream to the pool.
        let mut worker = self.worker.take().context("resume_unavailable")?;
        let marker = replay(task)?;
        ensure!(
            task.access == self.access && task.model == self.model && task.effort == self.effort,
            "resume_unavailable"
        );
        let mut io = if let Some(mut pipes) = self.pipes.take() {
            ensure!(
                task.session.as_deref() == Some(marker),
                "resume_unavailable"
            );
            // The live process does not prove the native sign-in is still
            // authorized. Probe again in fresh directories outside its home.
            let check = launch::Scratch::new(self.scratch.path()).context("sandbox_unavailable")?;
            ensure!(
                worker.login.reusable(self.network)
                    && worker.login == check.check(&self.executable, self.network).await?,
                "reauth_required"
            );
            // The sign-in check can take several seconds. Late frames still
            // belong to the previous turn, even if they name this session.
            ensure!(pipes.quiet(), crate::Interrupted);
            pipes.attach(output, task)
        } else {
            Peer::connect(&mut worker.child, output, task)?
        };
        io.output.emit(Event::Session(marker.into()))?;
        if let Some(project) = &mut self.project {
            project.turn(&mut io, &task.prompt, Some(&self.id)).await?;
        } else {
            stream::turn(&mut io, &task.prompt, &self.id).await?;
        }
        io.finish()?;
        self.pipes = Some(io.detach());
        self.worker = Some(worker);
        Ok(())
    }

    pub(super) fn alive(&mut self) -> bool {
        self.project
            .as_ref()
            .is_none_or(project::Connection::reusable)
            && self.worker.as_mut().is_some_and(|worker| {
                worker.login.reusable(self.network) && matches!(worker.child.try_wait(), Ok(None))
            })
            && self.pipes.as_mut().is_some_and(Pipes::quiet)
    }
}

pub(super) async fn run(
    providers: &Providers,
    task: Task,
    mut output: Box<dyn Runtime>,
    base: &Path,
) -> Result<()> {
    let replay = replay(&task)?;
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
        task.access,
        None,
    )
    .await?;
    if task.project() {
        let mut io = crate::Peer::connect(&mut worker.child, output, &task)?;
        project::Connection::default()
            .turn(&mut io, &task.prompt, None)
            .await?;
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
