//! Ordered conversation entries. A pending question is a separate, local
//! capability. Historical entries never authorize an answer or a tool.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Progress of a single step in an agent's plan.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum PlanStatus {
    Pending,
    InProgress,
    Completed,
}

/// One checklist entry in an agent's plan.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct PlanStep {
    pub step: String,
    pub status: PlanStatus,
}

/// Current state of a tool invocation.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum ToolState {
    Running,
    Completed,
    Failed,
    Declined,
    Interrupted,
}

/// A choice an agent offers for one question field.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

/// A single prompt and the answers it permits.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QuestionField {
    /// Opaque within this question. Never infer authorization from a label.
    pub field_id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    pub allow_text: bool,
}

/// An active request for user input on the execution owner.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Question {
    pub thread_id: String,
    pub turn_id: String,
    pub question_id: String,
    pub fields: Vec<QuestionField>,
    /// Unix time in milliseconds on the executing device.
    pub expires_at: u64,
}

/// A selected option or free-text response for a question field.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QuestionAnswer {
    pub field_id: String,
    /// An exact option label, or nonempty text only when allowText is true.
    #[schemars(length(min = 1, max = 4096))]
    pub value: String,
}

/// Continue the specified turn without answering its pending question.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct DismissQuestion {
    pub request_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub question_id: String,
}

/// Submit answers for every field of one pending question.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct AnswerQuestion {
    pub request_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub question_id: String,
    /// Exactly one answer for every field in the pending question.
    #[schemars(length(min = 1, max = 3))]
    #[serde(deserialize_with = "crate::input::objects")]
    pub answers: Vec<QuestionAnswer>,
}

/// A stable place in a turn. Replace by entryId when a message grows,
/// a plan changes or a tool finishes. Skip unfamiliar kinds.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Conversation containing this turn.
    pub thread_id: String,
    /// Device that signed the entry.
    pub owner_id: String,
    /// Sort first by this turn's number, then by position.
    pub turn_id: String,
    /// Unique across turns and stable across updates.
    pub entry_id: String,
    /// One-based within this turn. Gaps are allowed.
    pub position: u64,
    /// The kind and its fields appear alongside the identifiers.
    #[serde(flatten)]
    pub kind: EntryContent,
}

impl Entry {
    /// Return only user and assistant messages for text-only consumers.
    pub fn message(&self) -> Option<&Message> {
        match &self.kind {
            EntryContent::Message(message) => Some(message),
            _ => None,
        }
    }
}

/// Who sent a message. Instructions sent during a turn are user messages.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    User,
    Assistant,
}

/// A provider's distinction between a progress note and an answer.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum MessagePhase {
    Progress,
    Answer,
}

/// User input or a piece of assistant text of up to 32 KiB.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Message {
    pub role: Role,
    /// Omitted when the provider gives no phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<MessagePhase>,
    pub text: String,
    /// Initial user prompt only. Fetch bytes with attachment.read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 4))]
    pub attachments: Vec<crate::AttachmentRef>,
}

/// Result of a question that no longer accepts answers.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum QuestionState {
    Answered,
    Dismissed,
}

/// Whether the agent has finished shortening its context.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CompactionState {
    Running,
    Completed,
}

/// Where the host searched.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum SearchScope {
    Files,
}

/// Tool details verified by the host. Null means unavailable or withheld.
/// Treat an unfamiliar type as other.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ToolCall {
    /// A shell command. The exit code is null until the process exits.
    Command {
        command: Option<String>,
        exit_code: Option<i32>,
    },
    /// A file relative to the checkout. Protected paths are withheld.
    Read { path: Option<String> },
    /// An empty path names the root of the checkout.
    List { path: Option<String> },
    /// A literal query and its search scope.
    Search {
        query: Option<String>,
        scope: Option<SearchScope>,
    },
    /// Creation or replacement. Line counts are null until saved.
    Edit {
        path: Option<String>,
        created: Option<bool>,
        added: Option<u64>,
        removed: Option<u64>,
    },
    /// No details are available.
    Other,
}

/// Content of one entry, tagged by kind.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "camelCase")]
pub enum EntryContent {
    /// User input or assistant output.
    Message(Message),
    /// One invocation, updated in place when it ends.
    Tool {
        state: ToolState,
        call: ToolCall,
        /// Plain text, null while unavailable. Commands show stdout then stderr.
        output: Option<String>,
    },
    /// One checklist per turn. Empty steps clear it.
    Plan {
        explanation: Option<String>,
        steps: Vec<PlanStep>,
    },
    /// History only. A dismissal has no answers.
    Question {
        state: QuestionState,
        fields: Vec<QuestionField>,
        answers: Vec<QuestionAnswer>,
    },
    /// A context reduction by the provider.
    Compaction { state: CompactionState },
}
