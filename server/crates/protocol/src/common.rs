//! Shared request, acknowledgement, error and refresh messages.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A JSON object with no fields for methods that take no arguments.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Empty {}

/// Confirmation that a command succeeded.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Ack {
    pub ok: bool,
}

/// HTTP error body returned when a command is rejected.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Failure {
    pub error: Problem,
}

/// Stable error code and a human-readable explanation.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Problem {
    pub code: String,
    pub message: String,
}

/// A hint to reload the latest state after a server-sent event.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Refresh {
    /// Omitted if the client should refresh all accessible state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

/// Text added to one message of a running turn. The first piece creates the
/// message. Append when `offset` equals the UTF-8 length you have. Skip text you
/// already have. After a gap, read the conversation again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TextDelta {
    /// Conversation that contains the message.
    pub thread_id: String,
    /// Running turn that contains the message.
    pub turn_id: String,
    /// The message, as named in a conversation snapshot.
    pub entry_id: String,
    /// Order of the message within its turn.
    pub position: u64,
    /// UTF-8 byte offset of this text within the message.
    pub offset: u64,
    /// The new text. Never empty.
    pub text: String,
}

/// Accept a nonempty display label within a UTF-8 byte limit. Reject outer
/// whitespace, control characters and invisible directional overrides.
pub fn valid_label(s: &str, max: usize) -> bool {
    if s.is_empty() || s.len() > max || s.trim() != s {
        return false;
    }
    !s.chars().any(|c| {
        c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    })
}
