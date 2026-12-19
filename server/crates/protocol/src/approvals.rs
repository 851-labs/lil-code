//! Pending actions and one-time permission decisions on the execution owner.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A pending request to authorize a specific agent action.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Approval {
    pub thread_id: String,
    pub turn_id: String,
    pub approval_id: String,
    pub agent: String,
    pub cwd: String,
    /// Show the entire action, including the exact command or file preview.
    /// A client that cannot interpret it must never grant permission.
    pub action: Value,
    pub scope: String,
    pub choices: Vec<String>,
    /// Unix time in milliseconds, enforced on the owner.
    pub expires_at: u64,
}

/// The one-time choice available for a pending approval.
#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum Decision {
    AllowOnce,
    Deny,
}

/// Apply one decision to the identified pending action.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Respond {
    pub request_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub approval_id: String,
    #[serde(deserialize_with = "crate::input::name")]
    pub decision: Decision,
}
