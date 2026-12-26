//! Supervise a single committed turn independently of the requesting client.
//!
//! The supervisor survives a provider panic and owns finalization. The inner
//! task owns the provider lifetime, so cancellation stops it before review.
//! Only the turn's fenced `Sink` may publish progress or advance the queue.

mod access;
mod approval;
mod project;
pub(crate) mod scratch;
mod sink;
#[cfg(test)]
mod tests;
mod transcript;
mod workspace;

use crate::App;
use miso_protocol::{Access, Thread};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

pub(crate) use miso_agents::{Interrupted, Provider};
use miso_agents::{Outcome, Task};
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
    pub client_id: String,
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
            supervise(&sink, worker).await;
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

async fn supervise(sink: &Sink, worker: tokio::task::JoinHandle<(Outcome, Review)>) {
    let (outcome, review) = match worker.await {
        Ok(result) => result,
        Err(_) => (Outcome::Interrupted, Review::unavailable(&sink.thread)),
    };
    sink.finish(outcome, review).await;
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
    let outcome = tokio::select! {
        biased;
        _ = cancel.cancelled() => Outcome::Interrupted,
        result = timeout(PROVIDER_TIMEOUT, run(job, &sink)) => {
            result.unwrap_or(Outcome::Failed("timeout"))
        }
    };
    let review = workspace.review(&sink).await;
    (outcome, review)
}

async fn run(job: Job, sink: &Sink) -> Outcome {
    let Ok(profile) = sink.app.lock().map(|db| db.profile().to_owned()) else {
        return Outcome::Interrupted;
    };
    let providers = &sink.app.providers;
    // Unit tests exercise account admission with network enabled. Their
    // scripted workers must stay offline and never gain Keychain access.
    #[cfg(test)]
    let providers = &crate::Providers {
        network: false,
        ..providers.clone()
    };
    let scope = miso_agents::Scope {
        providers,
        profile: &profile,
        caller: &sink.client_id,
        folder: &sink.folder,
        thread: &sink.thread,
    };
    let slot = match sink
        .app
        .sessions
        .reserve(scope, &job.provider, job.session.is_some())
    {
        Ok(slot) => slot,
        Err(outcome) => return outcome,
    };
    let task = match provider_task(job, sink, slot.continues_claude()) {
        Ok(task) => task,
        Err(outcome) => return outcome,
    };
    let mut output = Transcript::new(sink.clone());
    if output.authorize().is_err() {
        return Outcome::Interrupted;
    }
    let authenticated = !matches!(task.provider, Provider::Fake);
    tokio::select! {
        biased;
        _ = sink.access_lost(), if authenticated => Outcome::Interrupted,
        _ = sink.save_while_running() => Outcome::Interrupted,
        result = slot.run(task, output) => result,
    }
}

fn provider_task(job: Job, sink: &Sink, continues_claude: bool) -> Result<Task, Outcome> {
    let access = job.thread.access;
    // Codex project turns are ephemeral. A cold Claude process and a change
    // in permissions also need bounded replay. Never double-send warm history.
    let prompt = if !continues_claude
        && (job.provider.project(access)
            || matches!(job.provider, Provider::ClaudeLogin)
            || (job.session.is_none() && !matches!(job.provider, Provider::Fake)))
    {
        replay_prompt(sink, &job.prompt)?
    } else {
        job.prompt
    };
    if job.provider.contains_credential(&prompt) {
        return Err(Outcome::Failed("worker_failed"));
    }
    // Only OpenCode uses a direct checkout. The other adapters receive
    // an empty directory from the sandbox and operate via typed callbacks.
    let cwd = if matches!(job.provider, Provider::OpenCode(_)) && access != Access::None {
        job.folder
    } else {
        PathBuf::new()
    };
    Ok(Task {
        prompt,
        cwd,
        image_urls: job.image_urls,
        provider: job.provider,
        access,
        session: job.session,
        model: job.thread.model,
        effort: job.thread.effort,
    })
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
            miso_agents::CLAUDE_HISTORY_LIMIT,
        )
        .map_err(|_| Outcome::Interrupted)?
    };
    // A newly selected key can occur in older messages. Check the
    // original strings before history is escaped for the provider.
    if page
        .entries
        .iter()
        .filter_map(miso_protocol::Entry::message)
        .any(|message| sink.provider.contains_credential(&message.text))
    {
        return Err(Outcome::Failed("worker_failed"));
    }
    miso_agents::claude_prompt(prompt, &page.turns, &page.entries, page.before.is_some())
        .map_err(|_| Outcome::Failed("worker_failed"))
}
