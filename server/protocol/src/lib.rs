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
model!(Issue{request_id:String,scopes:Vec<String>,project_id:Option<String>,account_id:Option<String>});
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
mod accounts;
pub use accounts::*;
mod threads;
pub use threads::*;
mod devices;
pub use devices::*;
