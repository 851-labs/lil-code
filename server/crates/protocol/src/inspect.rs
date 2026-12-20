//! Owner-only diagnostics that never initiate sign-in, token refresh or a model turn.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Request owner-only diagnostics for an agent and optional account.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct InspectAgent {
    /// fake, codex, claude or opencode.
    pub agent: String,
    /// A native login probe requires a named account bound on this device.
    pub account_id: Option<String>,
    /// Also request optional provider limits and token usage. Leave off for
    /// sign-in checks and model discovery so slow quota requests cannot block them.
    #[serde(default)]
    pub include_usage: bool,
}

/// Outcome of a local agent readiness check.
#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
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

/// Installation, sign-in and capability information without raw provider output.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct AgentInspection {
    pub agent: String,
    /// Configured executable, abbreviated under the local home directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// OpenCode requires v2 permissions. A v1 executable reports invalidExecutable even with a configured key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The built-in agent or a configured executable passed the version check.
    pub available: bool,
    /// True for a successful native sign-in check or the built-in agent. Portable keys are unverified.
    pub ready: bool,
    pub status: InspectionStatus,
    /// Codex models available to the login or aliases advertised by the CLI.
    pub models: Vec<AgentModel>,
    /// CLI-wide choices when model-specific capabilities aren't published.
    pub cli_reasoning_efforts: Vec<String>,
    /// Empty when the provider does not publish quota windows.
    pub limits: Vec<AgentLimit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<AgentUsage>,
}

/// A model or CLI alias and its advertised capabilities.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct AgentModel {
    pub id: String,
    /// Empty if the provider does not advertise input capabilities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_modalities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<bool>,
    pub reasoning_efforts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_reasoning_effort: Option<String>,
}

/// Usage of one provider-reported quota window.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct AgentLimit {
    /// primary or secondary, as reported by the provider.
    pub window: String,
    pub used_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_duration_mins: Option<u64>,
    /// Unix timestamp in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<u64>,
}

/// Optional token activity totals reported by a provider.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct AgentUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lifetime_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_daily_tokens: Option<u64>,
}
