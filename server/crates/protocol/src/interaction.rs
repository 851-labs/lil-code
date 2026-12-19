//! A turn's ordered activity log. A pending question is a separate, local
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

/// Category of operation reported by an agent.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum ToolKind {
    Command,
    FileChange,
    Read,
    Search,
    Mcp,
    Dynamic,
    Other,
}

/// An intermediate update to a running tool.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum ToolProgress {
    Working,
    Output,
    Changed,
}

/// Terminal state of a tool invocation.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum ToolOutcome {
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

/// An ordered plan, tool or question update in a turn's history.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[schemars(description = "")]
pub enum InteractionEvent {
    /// Replaces the previous checklist, including when steps is empty.
    PlanUpdated {
        explanation: Option<String>,
        steps: Vec<PlanStep>,
    },
    ToolStarted {
        tool_id: String,
        tool: ToolKind,
    },
    /// Coalesced progress. Read the transcript for the filtered tool result.
    ToolUpdated {
        tool_id: String,
        progress: ToolProgress,
    },
    ToolEnded {
        tool_id: String,
        outcome: ToolOutcome,
    },
    /// The client chose to continue without supplying input.
    QuestionDismissed {
        question_id: String,
    },
    QuestionAnswered {
        question_id: String,
        fields: Vec<QuestionField>,
        answers: Vec<QuestionAnswer>,
    },
}

/// Select a thread and optional turn for an activity snapshot.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct InteractionQuery {
    pub thread_id: String,
    /// Defaults to the thread's latest turn.
    pub turn_id: Option<String>,
}

/// Ordered activity and any question still pending on the execution owner.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct InteractionSnapshot {
    pub seq: i64,
    pub thread_id: String,
    pub turn_id: String,
    pub owner_id: String,
    /// Ordered from oldest to newest. Replace on each refresh.
    pub events: Vec<InteractionEvent>,
    /// Only present on the executing device while an answer can be accepted.
    pub pending: Option<Question>,
}
