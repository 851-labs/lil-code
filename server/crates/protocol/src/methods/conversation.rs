//! Thread history, input and turn control.

use super::{
    Method,
    Permission::{Owner, Scoped},
};
use crate::{
    Ack, AnswerQuestion, Attachment, AttachmentRef, Cancel, CancelSubagent, DismissQuestion,
    ForkThread, HistoryReceipt, ImportSession, InteractionQuery, InteractionSnapshot,
    ListSubagents, PreviewSession, QueueAdd, QueueQuery, QueueReceipt, QueueRemove, QueueResume,
    QueueUpdate, QueueView, ReadAttachment, Receipt, Respond, RetryTurn, RewindThread, Scope,
    SessionImported, SessionPreview, Snapshot, StartSubagent, StartThread, StartTurn, SteerReceipt,
    SteerTurn, Subagents, ThreadQuery, ThreadUpdate, Threads, ThreadsQuery, UploadAttachment,
    WaitSubagents,
};
use serde_json::json;

pub const APPROVAL_RESPOND: Method<Respond, Ack> = Method::mutation(
    "approval.respond",
    Scoped(Scope::Approve),
    "Answer a pending request once",
    || {
        json!({
            "requestId": "answer-1",
            "threadId": "t1",
            "turnId": "u1",
            "approvalId": "a1",
            "decision": "deny"
        })
    },
);

pub const ATTACHMENT_READ: Method<ReadAttachment, Attachment> = Method::query(
    "attachment.read",
    Scoped(Scope::Read),
    "Read one attachment and its standard base64 data",
    || {
        json!({
            "attachmentId": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        })
    },
);

pub const ATTACHMENT_UPLOAD: Method<UploadAttachment, AttachmentRef> = Method::mutation(
    "attachment.upload",
    Scoped(Scope::Run),
    "Upload bounded UTF-8 text, PNG or JPEG to a project",
    || {
        json!({
            "requestId": "upload-1",
            "projectId": "p1",
            "name": "note.txt",
            "mediaType": "text/plain",
            "dataBase64": "SGVsbG8="
        })
    },
);

pub const INTERACTION_READ: Method<InteractionQuery, InteractionSnapshot> = Method::query(
    "interaction.read",
    Scoped(Scope::Read),
    "Read a turn's plan, tool activity and current question",
    || json!({"threadId": "t1"}),
);

pub const QUESTION_DISMISS: Method<DismissQuestion, Ack> = Method::mutation(
    "question.dismiss",
    Scoped(Scope::Run),
    "Decline one live question without granting tool permission",
    || {
        json!({
            "requestId": "dismiss-1",
            "threadId": "t1",
            "turnId": "u1",
            "questionId": "q1"
        })
    },
);

pub const QUESTION_RESPOND: Method<AnswerQuestion, Ack> = Method::mutation(
    "question.respond",
    Scoped(Scope::Run),
    "Answer one pending question on the owner without granting tool access",
    || {
        json!({
            "requestId": "question-1",
            "threadId": "t1",
            "turnId": "u1",
            "questionId": "q1",
            "answers": [{"fieldId": "1", "value": "Brief"}]
        })
    },
);

pub const QUEUE_ADD: Method<QueueAdd, QueueReceipt> = Method::mutation(
    "queue.add",
    Scoped(Scope::Run),
    "Append a prompt after the current turn",
    || {
        json!({
            "requestId": "q1",
            "threadId": "t1",
            "turnId": "u1",
            "prompt": "Run checks"
        })
    },
);

pub const QUEUE_LIST: Method<QueueQuery, QueueView> = Method::query(
    "queue.list",
    Scoped(Scope::Read),
    "Read the local queue and steering status. Match named accounts with a run grant. Local sign-ins require the owner token",
    || json!({"threadId": "t1"}),
);

pub const QUEUE_REMOVE: Method<QueueRemove, Ack> = Method::mutation(
    "queue.remove",
    Scoped(Scope::Run),
    "Remove a pending prompt",
    || json!({"requestId": "q3", "threadId": "t1", "queueId": "j1"}),
);

pub const QUEUE_RESUME: Method<QueueResume, Receipt> = Method::mutation(
    "queue.resume",
    Scoped(Scope::Run),
    "Start the paused head after inspecting the last turn",
    || json!({"requestId": "q4", "threadId": "t1", "turnId": "u1", "queueId": "j1"}),
);

pub const QUEUE_UPDATE: Method<QueueUpdate, Ack> = Method::mutation(
    "queue.update",
    Scoped(Scope::Run),
    "Edit or move a pending prompt",
    || {
        json!({
            "requestId": "q2",
            "threadId": "t1",
            "queueId": "j1",
            "position": 1,
            "prompt": "Run tests"
        })
    },
);

pub const SESSION_IMPORT: Method<ImportSession, SessionImported> = Method::mutation(
    "session.import",
    Owner,
    "Share reviewed text as a read-only thread",
    || {
        json!({
            "requestId": "import-1",
            "projectId": "p1",
            "source": "codex",
            "path": "2026/01/02/rollout-example.jsonl",
            "previewDigest": "digest-from-preview",
            "confirmShared": true
        })
    },
);

pub const SESSION_PREVIEW: Method<PreviewSession, SessionPreview> = Method::query(
    "session.preview",
    Owner,
    "Review the text of one selected native session before sharing",
    || {
        json!({
            "projectId": "p1",
            "source": "codex",
            "path": "2026/01/02/rollout-example.jsonl"
        })
    },
);

pub const SUBAGENT_CANCEL: Method<CancelSubagent, Ack> = Method::mutation(
    "subagent.cancel",
    Scoped(Scope::Run),
    "Stop one matching child of a parent turn",
    || {
        json!({
            "requestId": "stop-child-1",
            "parentThreadId": "t1",
            "parentTurnId": "u1",
            "threadId": "t2",
            "turnId": "u2"
        })
    },
);

pub const SUBAGENT_LIST: Method<ListSubagents, Subagents> = Method::query(
    "subagent.list",
    Scoped(Scope::Read),
    "Read child statuses and terminal results for a parent turn on its owner",
    || json!({"parentThreadId": "t1", "parentTurnId": "u1"}),
);

pub const SUBAGENT_START: Method<StartSubagent, Receipt> = Method::mutation(
    "subagent.start",
    Scoped(Scope::Run),
    "Start a read-only child using the running parent’s checkout, agent, account and model",
    || {
        json!({
            "requestId": "child-1",
            "parentThreadId": "t1",
            "parentTurnId": "u1",
            "agent": "fake",
            "prompt": "Review the tests"
        })
    },
);

pub const SUBAGENT_WAIT: Method<WaitSubagents, Subagents> = Method::query(
    "subagent.wait",
    Scoped(Scope::Read),
    "Wait up to 30 seconds for child results, returning current statuses on timeout",
    || json!({"parentThreadId": "t1", "parentTurnId": "u1", "timeoutMs": 10000}),
);

pub const THREAD_FORK: Method<ForkThread, HistoryReceipt> = Method::mutation(
    "thread.fork",
    Scoped(Scope::Run),
    "Copy history through a turn without starting a run or restoring files",
    || json!({"requestId": "fork-1", "threadId": "t1", "turnId": "u1"}),
);

pub const THREAD_LIST: Method<ThreadsQuery, Threads> = Method::query(
    "thread.list",
    Scoped(Scope::Read),
    "List thread summaries",
    || json!({}),
);

pub const THREAD_READ: Method<ThreadQuery, Snapshot> = Method::query(
    "thread.read",
    Scoped(Scope::Read),
    "Read a page of turns with items and pending decisions",
    || json!({"threadId": "t1"}),
);

pub const THREAD_REWIND: Method<RewindThread, HistoryReceipt> = Method::mutation(
    "thread.rewind",
    Scoped(Scope::Run),
    "Fork through a turn and archive the source without restoring files",
    || {
        json!({
            "requestId": "rewind-1",
            "threadId": "t1",
            "turnId": "u1",
            "expectedHeadTurnId": "u2"
        })
    },
);

pub const THREAD_START: Method<StartThread, Receipt> = Method::mutation(
    "thread.start",
    Scoped(Scope::Run),
    "Create a thread and send the first prompt",
    || {
        json!({
            "requestId": "start-1",
            "projectId": "p1",
            "agent": "fake",
            "access": "edit",
            "location": {"kind": "local"},
            "prompt": "ask"
        })
    },
);

pub const THREAD_UPDATE: Method<ThreadUpdate, Ack> = Method::mutation(
    "thread.update",
    Scoped(Scope::Run),
    "Pin or archive a thread",
    || json!({"requestId": "pin-1", "threadId": "t1", "pinned": true}),
);

pub const TURN_CANCEL: Method<Cancel, Ack> = Method::mutation(
    "turn.cancel",
    Scoped(Scope::Run),
    "Stop the named turn",
    || json!({"requestId": "stop-1", "threadId": "t1", "turnId": "u2"}),
);

pub const TURN_RETRY: Method<RetryTurn, HistoryReceipt> = Method::mutation(
    "turn.retry",
    Scoped(Scope::Run),
    "Retry a selected prompt once on a new thread with fresh provider context",
    || json!({"requestId": "retry-1", "threadId": "t1", "turnId": "u1"}),
);

pub const TURN_START: Method<StartTurn, Receipt> = Method::mutation(
    "turn.start",
    Scoped(Scope::Run),
    "Send a follow-up prompt",
    || json!({"requestId": "follow-1", "threadId": "t1", "prompt": "wait"}),
);

pub const TURN_STEER: Method<SteerTurn, SteerReceipt> = Method::mutation(
    "turn.steer",
    Scoped(Scope::Run),
    "Submit input to a running fake or Codex turn",
    || {
        json!({
            "requestId": "s1",
            "threadId": "t1",
            "turnId": "u1",
            "prompt": "Focus on tests"
        })
    },
);
