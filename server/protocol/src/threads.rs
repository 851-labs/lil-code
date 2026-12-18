use super::{Deserialize, FileChange, JsonSchema, Serialize, Value};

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
model!(StartThread{request_id:String,project_id:String,#[serde(default)] location:Location,agent:Option<String>,account_id:Option<String>,model:Option<String>,#[serde(default)] access:Access,prompt:String});
model!(StartTurn {
    request_id: String,
    thread_id: String,
    prompt: String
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
model!(ThreadQuery{thread_id:String,before:Option<u64>,limit:Option<usize>});
model!(ThreadUpdate{request_id:String,thread_id:String,pinned:Option<bool>,archived:Option<bool>});
model!(ProjectUpdate {
    request_id: String,
    project_id: String,
    name: String
});
model!(Thread{
    thread_id:String,project_id:String,owner_id:String,title:String,agent:String,account_id:Option<String>,model:Option<String>,location:Location,base_commit:Option<String>,access:Access,turn_id:String,status:Status,updated_at:u64,
    #[serde(default)] pinned:bool, #[serde(default)] archived:bool, path:Option<String>,
});
model!(Turn{thread_id:String,owner_id:String,turn_id:String,number:u64,status:Status,error:Option<String>});
model!(Item {
    thread_id: String,
    owner_id: String,
    turn_id: String,
    item_id: String,
    position: u64,
    role: String,
    text: String
});
model!(Approval{thread_id:String,turn_id:String,approval_id:String,agent:String,cwd:String,action:Value,scope:String,choices:Vec<String>,expires_at:u64});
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
model!(Snapshot{seq:i64,thread:Thread,turns:Vec<Turn>,items:Vec<Item>,pending:Vec<Approval>,before:Option<u64>});
model!(Review{thread_id:String,turn_id:Option<String>});
model!(Patch{thread_id:String,turn_id:String,owner_id:String,files:Vec<FileChange>,preexisting:Vec<String>,available:bool});
