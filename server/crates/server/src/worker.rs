//! Supervise a single committed turn independently of the requesting client.
//!
//! The supervisor survives a provider panic and owns finalization. The inner
//! task owns the provider lifetime, so cancellation stops it before review.
//! Only the turn's fenced `Sink` may publish progress or advance the queue.

mod approval;
pub(crate) mod claude;
mod codex;
mod fake;
#[cfg(target_os = "macos")]
mod group;
pub(crate) mod native_codex;
mod opencode;
mod peer;
mod process;
mod redaction;
mod sink;
#[cfg(test)]
mod tests;
mod transcript;
mod workspace;

use crate::App;
use lil_code_protocol::{ReasoningEffort, Thread};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[cfg(target_os = "macos")]
pub(crate) use group::Group;
use peer::Peer;
#[cfg(test)]
use redaction::Filter;
pub(crate) use sink::Sink;
use transcript::{Event, Transcript};
use workspace::{Preparation, Review};

const PROVIDER_TIMEOUT: Duration = Duration::from_secs(3600);

/// Executables and network policy chosen by the server operator.
#[derive(Default)]
pub struct Providers {
    /// Trusted Claude Code binary for a local login on macOS.
    pub claude: Option<PathBuf>,
    /// Trusted Codex binary supporting the App Server protocol.
    pub codex: Option<PathBuf>,
    /// Trusted OpenCode v2 binary supporting ACP and ordered permission rules.
    pub opencode: Option<PathBuf>,
    /// Trusted GitHub CLI for explicit pull request operations.
    pub gh: Option<PathBuf>,
    /// Allow network access for provider processes and their child tools.
    pub network: bool,
}

impl Providers {
    /// Check local configuration and platform support. The authenticated
    /// inspection operation also checks sign-in and model availability.
    pub fn available(&self, agent: &str) -> bool {
        match agent {
            "fake" => true,
            "claude" => self.claude.is_some() && claude::NATIVE_LOGIN_SUPPORTED,
            "codex" => self.codex.is_some(),
            "opencode" => self.opencode.is_some(),
            _ => false,
        }
    }
}

/// The only supported agent and login combinations. Clones share the same
/// zeroized secret, including the final patch review after the worker exits.
#[derive(Clone)]
pub(crate) enum Provider {
    Fake,
    CodexLogin,
    ClaudeLogin,
    CodexKey(Arc<Zeroizing<String>>),
    OpenCode(Arc<Zeroizing<String>>),
}

impl Provider {
    fn native(&self) -> bool {
        matches!(self, Self::CodexLogin | Self::ClaudeLogin)
    }

    /// Empty disables key matching for workers that never receive an API key.
    fn redaction_key(&self) -> &str {
        match self {
            Self::CodexKey(key) | Self::OpenCode(key) => key.as_str(),
            Self::Fake | Self::CodexLogin | Self::ClaudeLogin => "",
        }
    }
}

/// Create this detached worktree before the first turn.
pub(crate) struct Worktree {
    pub root: PathBuf,
    pub base: String,
}

/// An authorized turn with its local checkout and any provider session.
pub(crate) struct Job {
    pub thread: Thread,
    pub prompt: String,
    pub image_urls: Vec<String>,
    pub folder: PathBuf,
    pub worktree: Option<Worktree>,
    pub provider: Provider,
    pub session: Option<String>,
}

/// Only the inputs an adapter needs after the workspace has been prepared.
struct Task {
    prompt: String,
    image_urls: Vec<String>,
    cwd: PathBuf,
    edit: bool,
    session: Option<String>,
    model: Option<String>,
    effort: Option<ReasoningEffort>,
    provider: Provider,
}

/// A stale turn, cancelled request or lost provider may not emit more output.
#[derive(Debug)]
pub(crate) struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Provider interrupted")
    }
}

impl std::error::Error for Interrupted {}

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
    let outcome = run(job, Transcript::new(sink.clone()), &cancel).await;
    let review = workspace.review(&sink, provider.redaction_key()).await;
    (outcome, review)
}

async fn run(job: Job, output: Transcript, cancel: &CancellationToken) -> Outcome {
    let provider = async move {
        if matches!(job.provider, Provider::Fake) {
            fake::run(&job.prompt, output).await
        } else {
            process::run(job, output).await
        }
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Outcome::Interrupted,
        result = timeout(PROVIDER_TIMEOUT, provider) => match result {
            Ok(Ok(())) => Outcome::Completed,
            Ok(Err(error)) => Outcome::provider_error(error),
            Err(_) => Outcome::Failed("timeout"),
        },
    }
}

/// A stop recorded in the database overrides this provisional outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Completed,
    Interrupted,
    Failed(&'static str),
}

impl Outcome {
    fn provider_error(error: anyhow::Error) -> Self {
        if error.is::<Interrupted>() {
            return Self::Interrupted;
        }
        // Never put provider output or arbitrary error messages in status.
        Self::Failed(match error.to_string().as_str() {
            "reauth_required" => "reauth_required",
            "resume_unavailable" => "resume_unavailable",
            "model_unavailable" => "model_unavailable",
            "sandbox_unavailable" => "sandbox_unavailable",
            "usage_limit" => "usage_limit",
            "rate_limited" => "rate_limited",
            "timeout" => "timeout",
            _ => "worker_failed",
        })
    }
}
