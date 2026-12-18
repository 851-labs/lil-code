//! Owner-only, local diagnostics. No login, token refresh request or model turn.
use super::{Deserialize, JsonSchema, Serialize};

model!(InspectAgent {
    /// fake, codex, claude or opencode.
    agent: String,
    /// A native login probe requires a named account bound on this device.
    account_id: Option<String>
});

#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum InspectionStatus {
    NotConfigured,
    InvalidExecutable,
    ProbeFailed,
    TimedOut,
    AccountRequired,
    NetworkDisabled,
    UnsupportedPlatform,
    CredentialConflict,
    ReauthenticationRequired,
    /// The server has a portable key. Its validity was not tested.
    KeyConfigured,
    Ready,
}

model!(AgentInspection {
    agent: String,
    /// Configured executable, abbreviated under the local home directory.
    #[serde(skip_serializing_if="Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    version: Option<String>,
    /// The built-in agent or a configured executable passed the version check.
    available: bool,
    /// True for a successful native sign-in check or the built-in agent. Portable keys are unverified.
    ready: bool,
    status: InspectionStatus,
    /// Codex models available to the login or aliases advertised by the CLI.
    models: Vec<AgentModel>,
    /// CLI-wide choices when model-specific capabilities aren't published.
    cli_reasoning_efforts: Vec<String>,
    /// Empty when the provider does not publish quota windows.
    limits: Vec<AgentLimit>,
    #[serde(skip_serializing_if="Option::is_none")]
    usage: Option<AgentUsage>
});

model!(AgentModel {
    id: String,
    /// Empty if the provider does not advertise input capabilities.
    #[serde(default, skip_serializing_if="Vec::is_empty")]
    input_modalities: Vec<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    default: Option<bool>,
    reasoning_efforts: Vec<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    default_reasoning_effort: Option<String>
});

model!(AgentLimit {
    /// primary or secondary, as reported by the provider.
    window: String,
    used_percent: f64,
    #[serde(skip_serializing_if="Option::is_none")]
    window_duration_mins: Option<u64>,
    /// Unix timestamp in seconds.
    #[serde(skip_serializing_if="Option::is_none")]
    resets_at: Option<u64>
});

model!(AgentUsage {
    #[serde(skip_serializing_if="Option::is_none")]
    lifetime_tokens: Option<u64>,
    #[serde(skip_serializing_if="Option::is_none")]
    peak_daily_tokens: Option<u64>
});
