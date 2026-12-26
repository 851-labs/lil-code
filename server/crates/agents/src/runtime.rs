//! Typed boundary between one adapter and its execution owner.
use anyhow::Result;
use futures_util::{future::BoxFuture, stream::BoxStream};
use miso_protocol::{EntryContent, MessagePhase, QuestionAnswer, QuestionField};
use serde_json::Value;

/// One claimed steering instruction for the current turn only.
pub struct Delivery {
    /// Opaque local ID, echoed on acknowledgement.
    pub id: String,
    /// User instruction that has passed the caller's policy checks.
    pub prompt: String,
}

impl Delivery {
    pub(crate) fn resolved(self, accepted: bool) -> Event {
        Event::Steered {
            id: self.id,
            prompt: accepted.then_some(self.prompt),
        }
    }
}

/// Ordered progress from a provider. The runtime commits each event before
/// returning. A rejected event stops the turn.
pub enum Event {
    /// Incremental assistant text.
    Text(String),
    /// Codex text with a turn-local message number and optional phase.
    /// An empty fragment can supply a phase after the last text delta.
    Codex(u64, Option<MessagePhase>, String),
    /// A private session handle for this device only.
    Session(String),
    /// A plan, tool or compaction with a host-generated entry ID.
    Entry(String, EntryContent),
    /// An acknowledged or rejected instruction.
    Steered {
        /// ID of the instruction originally claimed by the runtime.
        id: String,
        /// Only an accepted instruction may enter the transcript.
        prompt: Option<String>,
    },
}

/// Callbacks scoped to one already-authorized turn. Decisions and steering
/// are independent of the mutable transcript so provider withdrawals can
/// interrupt a wait. Dropping a decision future must withdraw its prompt.
pub trait Runtime: Send {
    /// Commit one event after rechecking ownership and turn identity.
    fn emit(&mut self, event: Event) -> Result<()>;

    /// Check a path against the same checkout policy as the operation.
    fn visible_path(&self, _path: &str, _directory: bool) -> bool {
        false
    }

    /// Request one host operation. Only an explicitly authorized project turn
    /// may implement this, and each write or command needs its own approval.
    fn project(
        &self,
        _tool: crate::ProjectTool,
    ) -> BoxFuture<'static, Result<crate::ProjectResult>> {
        Box::pin(async { anyhow::bail!("sandbox_unavailable") })
    }

    /// Request a single decision on the validated public action preview.
    fn approve(&self, _action: Value) -> BoxFuture<'static, Result<bool>> {
        Box::pin(async { Ok(false) })
    }

    /// Ask an ordinary non-secret question. Return validated answers in field
    /// order, or no answers on dismissal or expiry.
    fn ask(
        &self,
        _fields: Vec<QuestionField>,
        _wait_ms: Option<u64>,
    ) -> BoxFuture<'static, Result<Option<Vec<QuestionAnswer>>>> {
        Box::pin(async { Ok(None) })
    }

    /// Yield claimed instructions for this turn. The adapter waits for an
    /// acknowledgement before polling for another instruction.
    fn steering(&self) -> BoxStream<'static, Result<Delivery>> {
        Box::pin(futures_util::stream::pending())
    }
}

/// A stale turn, cancelled request or lost provider may not emit more output.
#[derive(Debug, thiserror::Error)]
#[error("Provider interrupted")]
pub struct Interrupted;

/// A provisional result. The runtime owns cancellation and finalization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// All output was acknowledged and the provider completed.
    Completed,
    /// The session or the right to publish progress was lost.
    Interrupted,
    /// A stable error code, without provider diagnostics.
    Failed(&'static str),
}

impl Outcome {
    pub(crate) fn provider_error(error: anyhow::Error) -> Self {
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
            "busy" => "busy",
            "timeout" => "timeout",
            _ => "worker_failed",
        })
    }
}

#[cfg(test)]
mod tests;
