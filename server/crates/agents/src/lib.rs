//! Sandboxed agent sessions and single-turn adapters.
//!
//! The caller selects an account and checkout and owns cancellation, timeouts
//! and durable state. Adapters translate private provider frames into typed
//! callbacks. Each turn owns its own outputs and pending decisions.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod acp;
mod claude;
mod codex;
mod fake;
#[cfg(target_os = "macos")]
mod group;
pub mod inspect;
pub mod login;
mod native_codex;
mod opencode;
mod peer;
mod process;
mod project;
mod redaction;
mod runtime;
mod sessions;
mod tools;

pub use acp::gemini_model;
pub use claude::{MAX_HISTORY_TURNS as CLAUDE_HISTORY_LIMIT, with_history as claude_prompt};
#[cfg(target_os = "macos")]
pub use group::Group;
pub use native_codex::recover_logins as recover_codex_logins;
pub use project::{ProjectResult, ProjectTool};
pub use runtime::{Delivery, Event, Interrupted, Outcome, Runtime};
pub use sessions::{Reservation, Scope, Sessions};

use lil_code_protocol::{Access, Patch, ReasoningEffort};
use lil_code_sandbox as sandbox;
use peer::Peer;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use zeroize::Zeroizing;

fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Executables and network policy chosen by the server operator.
#[derive(Clone, Default)]
pub struct Providers {
    /// Trusted Claude Code binary for a device-local login.
    pub claude: Option<PathBuf>,
    /// Trusted Codex binary supporting the App Server protocol.
    pub codex: Option<PathBuf>,
    /// Trusted OpenCode v2 binary supporting ACP and ordered permission rules.
    pub opencode: Option<PathBuf>,
    /// Trusted Gemini CLI for explicit, folderless ACP conversations.
    pub gemini: Option<PathBuf>,
    /// Trusted Antigravity CLI for explicit, folderless ACP conversations.
    pub antigravity: Option<PathBuf>,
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
            "gemini" => self.gemini.is_some(),
            "antigravity" => self.antigravity.is_some(),
            _ => false,
        }
    }
}

/// An authorized login method. Clones share the same zeroized secret,
/// including during the caller's final patch review after the worker exits.
#[derive(Clone)]
pub enum Provider {
    /// Deterministic in-process agent for offline use.
    Fake,
    /// Text-only native Codex sign-in in an empty working directory.
    CodexLogin,
    /// Text-only native Claude Code sign-in.
    ClaudeLogin,
    /// Restricted Codex with explicit tool callbacks to the execution owner.
    CodexProject,
    /// Restricted Claude Code with explicit tool callbacks to the execution owner.
    ClaudeProject,
    /// Codex with an ephemeral OpenAI API key.
    CodexKey(Arc<Zeroizing<String>>),
    /// OpenCode with an OpenAI API key.
    OpenCode(Arc<Zeroizing<String>>),
    /// Gemini CLI with a dedicated Gemini API key.
    Gemini(Arc<Zeroizing<String>>),
    /// Antigravity with a dedicated Gemini API key.
    Antigravity(Arc<Zeroizing<String>>),
}

impl Provider {
    /// Whether this turn uses the device owner's subscription sign-in.
    pub fn native(&self) -> bool {
        matches!(
            self,
            Self::CodexLogin | Self::ClaudeLogin | Self::CodexProject | Self::ClaudeProject
        )
    }

    /// Whether the owner handles project operations through scoped callbacks.
    pub fn project(&self, access: Access) -> bool {
        access != Access::None
            && matches!(
                self,
                Self::CodexProject | Self::ClaudeProject | Self::CodexKey(_)
            )
    }

    /// Check a prompt or reply before storing or transmitting it.
    pub fn contains_credential(&self, text: &str) -> bool {
        let key = self.redaction_key();
        !key.is_empty() && text.contains(key)
    }

    /// Check decoded JSON keys and values, including escaped input.
    pub fn contains_credential_in(&self, value: &serde_json::Value) -> bool {
        let key = self.redaction_key();
        !key.is_empty() && redaction::contains_key(value, key)
    }

    /// Suppress a complete patch if any path or content contains the key.
    pub fn protect_patch(&self, patch: &mut Patch) {
        redaction::protect_patch(patch, self.redaction_key());
    }

    fn redaction_key(&self) -> &str {
        match self {
            Self::CodexKey(key)
            | Self::OpenCode(key)
            | Self::Gemini(key)
            | Self::Antigravity(key) => key.as_str(),
            Self::Fake
            | Self::CodexLogin
            | Self::ClaudeLogin
            | Self::CodexProject
            | Self::ClaudeProject => "",
        }
    }
}

/// Only the inputs an adapter needs after the workspace has been prepared.
pub struct Task {
    /// Current prompt, including any prepared Claude replay context.
    pub prompt: String,
    /// Validated image data URLs for the selected model.
    pub image_urls: Vec<String>,
    /// Authorized checkout. Only OpenCode with explicit project access uses it.
    pub cwd: PathBuf,
    /// This turn's permission. Native providers never mount the checkout,
    /// even when the owner accepts approved changes through project tools.
    pub access: Access,
    /// Locally persisted provider session to resume, if any.
    pub session: Option<String>,
    /// Selected provider model or its default.
    pub model: Option<String>,
    /// Optional provider reasoning setting.
    pub effort: Option<ReasoningEffort>,
    /// Authorized account and login method for this turn.
    pub provider: Provider,
}

impl Task {
    fn project(&self) -> bool {
        self.provider.project(self.access)
    }

    /// Permission to edit via a tool request is distinct from permission
    /// to mount a writable checkout in a provider process.
    fn writable_checkout(&self) -> bool {
        matches!(self.provider, Provider::OpenCode(_)) && self.access == Access::Edit
    }
}

/// Run one turn in a private worker home beneath the trusted, locked profile.
///
/// The caller fences the canonical UUID thread ID and handles durable completion.
/// Only a successful turn flushes incomplete credential prefixes. Errors crossing
/// this boundary contain no provider messages, diagnostics or input.
pub async fn run(
    providers: &Providers,
    profile: &Path,
    thread_id: &str,
    task: Task,
    mut runtime: impl Runtime + 'static,
) -> Outcome {
    let result = match &task.provider {
        Provider::Fake => fake::run(&task.prompt, &mut runtime).await,
        Provider::CodexKey(key)
        | Provider::OpenCode(key)
        | Provider::Gemini(key)
        | Provider::Antigravity(key)
            if key.is_empty() || !key.is_ascii() =>
        {
            return Outcome::Failed("reauth_required");
        }
        _ => process::run(providers, profile, thread_id, task, Box::new(runtime)).await,
    };
    match result {
        Ok(()) => Outcome::Completed,
        Err(error) => Outcome::provider_error(error),
    }
}
