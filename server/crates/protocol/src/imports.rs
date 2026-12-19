//! Native sessions are imported as reviewed text history. No provider
//! session handle, account identifier, source path or tool input is shared.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Native provider format used to decode a local session file.
#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum SessionSource {
    Codex,
    Claude,
}

/// Select one local session for review before sharing it.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct PreviewSession {
    pub project_id: String,
    #[serde(deserialize_with = "crate::input::name")]
    pub source: SessionSource,
    /// One .jsonl file below ~/.codex/sessions or ~/.claude/projects.
    /// Relative paths start in the selected provider's session directory.
    pub path: String,
}

/// Import the exact text preview confirmed by the owner.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ImportSession {
    pub request_id: String,
    pub project_id: String,
    #[serde(deserialize_with = "crate::input::name")]
    pub source: SessionSource,
    pub path: String,
    /// Must match the reviewed session.preview result.
    pub preview_digest: String,
    /// Set true after reviewing all text that will be shared with paired devices.
    pub confirm_shared: bool,
}

/// Provider and digests identifying a reviewed session import.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ImportOrigin {
    pub source: SessionSource,
    /// Hash of the project, source and native session ID.
    pub fingerprint: String,
    /// Digest of the reviewed, normalized conversation.
    pub preview_digest: String,
    /// Always true. This is a transcript, with no attached agent session.
    pub history_only: bool,
}

/// One visible message from a native transcript.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SessionMessage {
    pub role: String,
    pub text: String,
}

/// Text and redaction count presented for import review.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SessionPreview {
    pub origin: ImportOrigin,
    /// Complete visible text in chronological order. Tools, images, reasoning
    /// and metadata are excluded. Review prose for additional sensitive data.
    pub messages: Vec<SessionMessage>,
    pub redacted_messages: u32,
}

/// The history-only thread corresponding to the reviewed import.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SessionImported {
    pub thread_id: String,
    pub existing: bool,
    pub origin: ImportOrigin,
}
