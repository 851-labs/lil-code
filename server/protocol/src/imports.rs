//! Native sessions are imported as reviewed text history. No provider
//! session handle, account identifier, source path or tool input is shared.
use super::{Deserialize, JsonSchema, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum SessionSource {
    Codex,
    Claude,
}

model!(PreviewSession {
    project_id: String,
    source: SessionSource,
    /// One .jsonl file below ~/.codex/sessions or ~/.claude/projects.
    /// Relative paths start in the selected provider's session directory.
    path: String,
});
model!(ImportSession {
    request_id: String,
    project_id: String,
    source: SessionSource,
    path: String,
    /// Must match the reviewed session.preview result.
    preview_digest: String,
    /// Set true after reviewing all text that will be shared with paired devices.
    confirm_shared: bool,
});

model!(ImportOrigin {
    source: SessionSource,
    /// Hash of the project, source and native session ID.
    fingerprint: String,
    /// Digest of the reviewed, normalized conversation.
    preview_digest: String,
    /// Always true. This is a transcript, with no attached agent session.
    history_only: bool,
});
model!(SessionMessage {
    role: String,
    text: String,
});
model!(SessionPreview {
    origin: ImportOrigin,
    /// Complete visible text in chronological order. Tools, images, reasoning
    /// and metadata are excluded. Review prose for additional sensitive data.
    messages: Vec<SessionMessage>,
    redacted_messages: u32,
});
model!(SessionImported {
    thread_id: String,
    existing: bool,
    origin: ImportOrigin,
});
