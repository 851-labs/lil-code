//! Version 1 client messages. This crate performs no IO and has no
//! dependency on a running daemon, SQLite or any provider binary.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

macro_rules! model {
    ($name:ident {$($(#[$attr:meta])* $key:ident : $t:ty),* $(,)?})=>{
        #[derive(Clone,Serialize,Deserialize,JsonSchema)]
        #[serde(deny_unknown_fields,rename_all="camelCase")]
        pub struct $name { $($(#[$attr])* pub $key:$t,)* }
    }
}

model!(Empty {});
model!(Failure { error: Problem });
model!(Problem {
    code: String,
    message: String
});
model!(Refresh {
    /// Omitted if the client should refresh all accessible state.
    #[serde(default,skip_serializing_if="Option::is_none")]
    project_id:Option<String>
});
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    Read,
    Run,
    Approve,
    FileRead,
    FileWrite,
    Git,
    Mcp,
    Extension,
    /// Host user shell access. Requires an explicit trusted project.
    Terminal,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Run => "run",
            Self::Approve => "approve",
            Self::FileRead => "fileRead",
            Self::FileWrite => "fileWrite",
            Self::Git => "git",
            Self::Mcp => "mcp",
            Self::Extension => "extension",
            Self::Terminal => "terminal",
        }
    }
}
model!(Describe { method: String });
model!(Hello{version:u8,device_id:String,capabilities:Vec<String>,max_request_bytes:usize});
model!(Info {
    name: String,
    summary: String,
    grant: String,
    mutation: bool
});
model!(Catalog{methods:Vec<Info>});
model!(Description {
    method: Info,
    input_schema: Value,
    result_schema: Value,
    example: Value
});
model!(Grant{client_id:String,scopes:Vec<String>,project_id:Option<String>,account_id:Option<String>});
model!(Issue {
    request_id: String,
    /// At least one permission. Owner authority cannot be delegated.
    #[schemars(length(min=1))]
    scopes: Vec<Scope>,
    /// Confirm the client may run commands with full host-user permissions.
    /// Required when granting terminal, otherwise omit.
    #[serde(default)]
    allow_host_shell: bool,
    /// Required for all checkout permissions. Restricted clients cannot read group settings.
    project_id: Option<String>,
    /// Explicitly allow runs with this named account. Requires run and projectId.
    account_id: Option<String>
});
model!(Issued {
    client_id: String,
    token: String
});
model!(Revoke {
    request_id: String,
    client_id: String
});
model!(Ack { ok: bool });
model!(Register{request_id:String,path:String,name:Option<String>,#[serde(default)] trusted:bool});
model!(Bind {
    request_id: String,
    project_id: String,
    path: String,
    trusted: bool
});
model!(Project {
    project_id: String,
    name: String
});
model!(Binding {
    path: String,
    trusted: bool
});
model!(ProjectView{project_id:String,name:String,path:Option<String>,trusted:bool});
model!(Projects{projects:Vec<ProjectView>});
model!(ProjectId { project_id: String });

impl Grant {
    pub fn allows(&self, scope: &str) -> bool {
        scope == "discover" || self.scopes.iter().any(|s| s == "admin" || s == scope)
    }
    pub fn permits(&self, project: &str) -> bool {
        self.project_id.as_deref().is_none_or(|p| p == project)
    }
}
model!(FileChange {
    path: String,
    status: String,
    patch: String,
    truncated: bool
});
mod inspect;
pub use inspect::*;
mod attachments;
pub use attachments::*;
mod accounts;
pub use accounts::*;
mod history;
pub use history::*;
mod imports;
pub use imports::*;
mod threads;
pub use threads::*;
mod delegation;
pub use delegation::*;
mod restore;
pub use restore::*;
mod devices;
pub use devices::*;
mod remote;
pub use remote::*;

mod queue;
pub use queue::*;
mod interaction;
pub use interaction::*;
mod files;
pub use files::*;
mod vcs;
pub use vcs::*;
mod pulls;
pub use pulls::*;
mod extensions;
pub use extensions::*;
mod mcp;
pub use mcp::*;
mod terminal;
pub use terminal::*;
mod tasks;
pub use tasks::*;
