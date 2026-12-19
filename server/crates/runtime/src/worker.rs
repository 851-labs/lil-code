//! Supervise a single committed turn independently of the requesting client.
//!
//! The supervisor survives a provider panic and owns finalization. The inner
//! task owns the provider lifetime, so cancellation stops it before review.
//! Only the turn's fenced `Sink` may publish progress or advance the queue.

mod approval;
mod project;
pub(crate) mod scratch;
mod sink;
#[cfg(test)]
mod tests;
mod transcript;
mod workspace;

use crate::App;
use lil_code_protocol::{Access, Thread};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

pub(crate) use lil_code_agents::{Interrupted, Provider};
use lil_code_agents::{Outcome, Task};
pub(crate) use sink::Sink;
use transcript::Transcript;
use workspace::{Preparation, Review};

const PROVIDER_TIMEOUT: Duration = Duration::from_secs(3600);

/// Create this detached worktree before the first turn.
pub(crate) struct Worktree {
    pub root: PathBuf,
    pub base: String,
}

/// An authorized turn with its local checkout and any provider session.
pub(crate) struct Job {
    pub peer: Option<String>,
    pub thread: Thread,
    pub prompt: String,
    pub image_urls: Vec<String>,
    pub folder: PathBuf,
    pub worktree: Option<Worktree>,
    pub provider: Provider,
    pub session: Option<String>,
}

impl App {
    pub(crate) fn launch(self: &Arc<Self>, job: Job) {
        let cancel = self.shutdown.child_token();
        let turn_id = job.thread.turn_id.clone();
        self.running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(turn_id.clone(), cancel.clone());

        let app = self.clone();
        tokio::spawn(async move {
            let sink = Sink::new(app.clone(), &job);
            let worker = tokio::spawn(execute(job, sink.clone(), cancel));
            let (outcome, review) = match worker.await {
                Ok(result) => result,
                Err(_) => (Outcome::Interrupted, Review::unavailable(&sink.thread)),
            };
            sink.finish(outcome, review).await;
            // Shutdown waits for this registry, including any final write retries.
            app.running
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&turn_id);
        });
    }

    pub(crate) fn stop(&self, id: &str) {
        if let Some(token) = self
            .running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
        {
            token.cancel();
        }
    }
}

async fn execute(job: Job, sink: Sink, cancel: CancellationToken) -> (Outcome, Review) {
    let workspace = match workspace::prepare(&job, &sink, &cancel).await {
        Ok(Preparation::Ready(workspace)) => workspace,
        Ok(Preparation::Interrupted) => {
            return (Outcome::Interrupted, Review::unavailable(&sink.thread));
        }
        Err(error) => {
            let outcome = if cancel.is_cancelled() {
                Outcome::Interrupted
            } else {
                Outcome::Failed(error.code)
            };
            return (outcome, Review::unavailable(&sink.thread));
        }
    };

    // Changes may exist even on cancellation, timeout or provider failure.
    let provider = job.provider.clone();
    let outcome = tokio::select! {
        biased;
        _ = cancel.cancelled() => Outcome::Interrupted,
        result = timeout(PROVIDER_TIMEOUT, run(job, &sink)) => {
            result.unwrap_or(Outcome::Failed("timeout"))
        }
    };
    let review = workspace.review(&sink, &provider).await;
    (outcome, review)
}

async fn run(job: Job, sink: &Sink) -> Outcome {
    let Ok(profile) = sink.app.lock().map(|db| db.profile().to_owned()) else {
        return Outcome::Interrupted;
    };
    let prompt = if job.provider.project() || matches!(job.provider, Provider::ClaudeLogin) {
        match replay_prompt(sink, &job.prompt) {
            Ok(prompt) => prompt,
            Err(error) => return error,
        }
    } else {
        job.prompt
    };
    let output = Transcript::new(sink.clone(), job.provider.clone());
    // A native project provider receives the same empty, read-only working
    // directory as a chat. Only its typed host callbacks can request edits.
    let edit = !job.provider.native() && job.thread.access == Access::Edit;
    let task = Task {
        prompt,
        cwd: job.folder,
        image_urls: job.image_urls,
        provider: job.provider,
        edit,
        session: job.session,
        model: job.thread.model,
        effort: job.thread.effort,
    };
    let providers = &sink.app.providers;
    // Unit tests exercise account admission with network enabled. Their
    // scripted workers must stay offline and never gain Keychain access.
    #[cfg(test)]
    let providers = &crate::Providers {
        network: false,
        ..providers.clone()
    };
    let project = task.provider.project();
    tokio::select! {
        biased;
        _ = sink.project_access_lost(), if project => Outcome::Interrupted,
        result = lil_code_agents::run(providers, &profile, &job.thread.thread_id, task, output) => result,
    }
}

// The owner fences the current turn before reading completed, branch-local
// history. Only the adapter knows how to format it for the provider.
fn replay_prompt(sink: &Sink, prompt: &str) -> Result<String, Outcome> {
    let page = {
        let db = sink.app.lock().map_err(|_| Outcome::Interrupted)?;
        let (thread, current) = sink.current(&db).map_err(|_| Outcome::Interrupted)?;
        let inherited = thread
            .origin
            .as_ref()
            .map_or(0, |origin| origin.inherited_turns);
        db.completed_history(
            &thread,
            inherited,
            current.number,
            lil_code_agents::CLAUDE_HISTORY_LIMIT,
        )
        .map_err(|_| Outcome::Interrupted)?
    };
    lil_code_agents::claude_prompt(prompt, &page.turns, &page.items, page.before.is_some())
        .map_err(|_| Outcome::Failed("worker_failed"))
}
