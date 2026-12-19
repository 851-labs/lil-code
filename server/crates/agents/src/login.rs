//! Browser handoff for the official CLIs. The provider generates the request,
//! keeps the PKCE verifier and redeems the code on the execution host. Both
//! ends check the complete browser destination. No URL is accepted as an RPC
//! input and no provider response or credential is returned to the controller.

mod browser;
mod challenge;
#[cfg(target_os = "linux")]
mod linux;

pub use browser::Browser;
#[cfg(target_os = "linux")]
pub use linux::{Installed, Session, Verified};

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// A device-local subscription login supported by both sides of the handoff.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    /// Codex CLI using ChatGPT.
    Codex,
    /// Claude Code using a Claude subscription.
    Claude,
}

impl Agent {
    /// The same identifier used by the named account and CLI flags.
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }
}

/// Coarse outcomes only. CLI output, callback data, paths, and HTTP errors
/// can contain secrets and must never be forwarded or logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// This host has no suitable provider or provider networking is disabled.
    #[error("Provider sign-in unavailable")]
    Unavailable,
    /// The native credential location is already occupied.
    #[error("Existing sign-in")]
    Occupied,
    /// Another local profile is authorizing the same native CLI.
    #[error("Sign-in in progress")]
    Busy,
    /// The installed CLI produced an unsupported authorization request.
    #[error("Unsupported provider login")]
    Unsupported,
    /// Another application is using the provider's loopback port.
    #[error("Provider callback port in use")]
    PortBusy,
    /// The provider declined or the user cancelled.
    #[error("Authorization declined")]
    Declined,
    /// The provider did not confirm a usable subscription.
    #[error("Sign-in failed")]
    Failed,
}

/// A one-use browser reply. Never include this type in a durable receipt.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    state: String,
    code: String,
}

impl Drop for Answer {
    fn drop(&mut self) {
        self.state.zeroize();
        self.code.zeroize();
    }
}
