use super::{
    AttachmentRef, Deserialize, FileChange, HistoryOrigin, ImportOrigin, JsonSchema, Serialize,
    Value,
};

#[derive(Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "camelCase")]
pub enum Location {
    #[default]
    Local,
    NewWorktree {
        base: String,
    },
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    #[default]
    Read,
    Edit,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Running,
    Waiting,
    Stopping,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}
impl Status {
    pub fn active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting | Self::Stopping)
    }
}
model!(Agent {
    agent: String,
    available: bool,
    requires_account: bool
});
model!(Agents{agents:Vec<Agent>});
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}
impl ReasoningEffort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

model!(StartThread {
    /// Reuse only when retrying the same input against the same profile.
    request_id: String,
    project_id: String,
    /// Local by default. A new worktree starts at the selected Git commit.
    #[serde(default)]
    location: Location,
    /// Choose fake, codex, opencode or claude. Omit to use shared defaults.
    agent: Option<String>,
    /// Explicit agents require an explicit matching account for provider runs.
    account_id: Option<String>,
    /// OpenCode requires an advertised openai/ model.
    model: Option<String>,
    /// Optional Codex or Claude reasoning effort from agent.inspect.
    #[serde(default,skip_serializing_if="Option::is_none")]
    effort: Option<ReasoningEffort>,
    /// Read-only unless the caller explicitly requests edit access.
    #[serde(default)]
    access: Access,
    /// Nonblank, at most 128 KiB of UTF-8.
    prompt: String,
    /// Up to four distinct uploads from this project. Images require Codex.
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    #[schemars(length(max=4))]
    attachment_ids: Vec<String>
});
model!(StartTurn {
    request_id: String,
    thread_id: String,
    prompt: String,
    /// Up to four distinct uploads from this project. Images require Codex.
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    #[schemars(length(max=4))]
    attachment_ids: Vec<String>
});
model!(Receipt {
    thread_id: String,
    turn_id: String
});
model!(Cancel {
    request_id: String,
    thread_id: String,
    turn_id: String
});
model!(ThreadsQuery{project_id:Option<String>,#[serde(default)] include_archived:bool});
model!(ThreadQuery {
    thread_id: String,
    /// Omit for the most recent turns. Use the returned before value to go back.
    before: Option<u64>,
    /// 1 to 100 complete turns. Defaults to 20. Pages are also byte-limited.
    #[schemars(range(min=1,max=100))]
    limit: Option<usize>
});
model!(ThreadUpdate{request_id:String,thread_id:String,pinned:Option<bool>,archived:Option<bool>});
model!(ProjectUpdate {
    request_id: String,
    project_id: String,
    name: String
});
model!(Thread {
    thread_id: String,
    project_id: String,
    /// Only this device may run, cancel or answer approvals on this thread.
    owner_id: String,
    title: String,
    agent: String,
    account_id: Option<String>,
    model: Option<String>,
    /// Optional Codex or Claude reasoning effort from agent.inspect.
    #[serde(default,skip_serializing_if="Option::is_none")]
    effort: Option<ReasoningEffort>,
    location: Location,
    base_commit: Option<String>,
    access: Access,
    turn_id: String,
    status: Status,
    updated_at: u64,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    archived: bool,
    /// Parent turn of a single-turn child. Authority stays on the owner.
    #[serde(default,skip_serializing_if="Option::is_none")]
    parent: Option<super::ListSubagents>,
    /// Present only on a non-destructive fork, rewind or retry.
    #[serde(default,skip_serializing_if="Option::is_none")]
    origin: Option<HistoryOrigin>,
    /// Present only for imported, read-only history.
    #[serde(default, skip_serializing_if="Option::is_none")]
    imported: Option<ImportOrigin>,
    /// Local checkout path. Null on a replica.
    path: Option<String>
});
model!(Turn{thread_id:String,owner_id:String,turn_id:String,number:u64,status:Status,error:Option<String>});
model!(Item {
    thread_id: String,
    owner_id: String,
    turn_id: String,
    item_id: String,
    position: u64,
    role: String,
    text: String,
    /// User input only. Fetch the bytes separately with attachment.read.
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    #[schemars(length(max=4))]
    attachments: Vec<AttachmentRef>
});
model!(Approval {
    thread_id: String,
    turn_id: String,
    approval_id: String,
    agent: String,
    cwd: String,
    /// Show the entire action, including the exact command or file preview.
    /// A client that cannot interpret it must never grant permission.
    action: Value,
    scope: String,
    choices: Vec<String>,
    /// Unix time in milliseconds, enforced on the owner.
    expires_at: u64
});
#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    AllowOnce,
    Deny,
}
model!(Respond {
    request_id: String,
    thread_id: String,
    turn_id: String,
    approval_id: String,
    decision: Decision
});
model!(Threads{threads:Vec<Thread>});
model!(Snapshot {
    /// Local record sequence. Not a cursor for replaying events.
    seq: i64,
    thread: Thread,
    turns: Vec<Turn>,
    items: Vec<Item>,
    pending: Vec<Approval>,
    /// Exclusive turn number for the next page. Null ends pagination.
    before: Option<u64>
});
model!(Review{thread_id:String,turn_id:Option<String>});
model!(Patch {
    thread_id: String,
    turn_id: String,
    owner_id: String,
    files: Vec<FileChange>,
    /// Files already dirty at turn start that changed again.
    preexisting: Vec<String>,
    /// True if protected filenames were excluded from the review.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    omitted: bool,
    /// False means review was unavailable. Do not display a clean checkout.
    available: bool
});
