//! A turn's ordered activity log. A pending question is a separate, local
//! capability. Historical entries never authorize an answer or a tool.
use super::{Deserialize, JsonSchema, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PlanStatus {
    Pending,
    InProgress,
    Completed,
}
model!(PlanStep {
    step: String,
    status: PlanStatus
});

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ToolKind {
    Command,
    FileChange,
    Read,
    Search,
    Mcp,
    Dynamic,
    Other,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ToolProgress {
    Working,
    Output,
    Changed,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ToolOutcome {
    Completed,
    Failed,
    Declined,
    Interrupted,
}

model!(QuestionOption {
    label: String,
    description: String
});
model!(QuestionField {
    /// Opaque within this question. Never infer authorization from a label.
    field_id: String,
    header: String,
    question: String,
    options: Vec<QuestionOption>,
    allow_text: bool
});
model!(Question {
    thread_id: String,
    turn_id: String,
    question_id: String,
    fields: Vec<QuestionField>,
    /// Unix time in milliseconds on the executing device.
    expires_at: u64
});
model!(QuestionAnswer {
    field_id: String,
    /// An exact option label, or nonempty text only when allowText is true.
    #[schemars(length(min = 1, max = 4096))]
    value: String
});
model!(DismissQuestion {
    request_id: String,
    thread_id: String,
    turn_id: String,
    question_id: String,
});
model!(AnswerQuestion {
    request_id: String,
    thread_id: String,
    turn_id: String,
    question_id: String,
    /// Exactly one answer for every field in the pending question.
    #[schemars(length(min=1,max=3))]
    answers: Vec<QuestionAnswer>
});

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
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

model!(InteractionQuery {
    thread_id: String,
    /// Defaults to the thread's latest turn.
    turn_id: Option<String>
});
model!(InteractionSnapshot {
    seq: i64,
    thread_id: String,
    turn_id: String,
    owner_id: String,
    /// Ordered from oldest to newest. Replace on each refresh.
    events: Vec<InteractionEvent>,
    /// Only present on the executing device while an answer can be accepted.
    pending: Option<Question>
});
