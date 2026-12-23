//! Client permissions, optional restrictions and token lifecycle.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A permission the profile owner can delegate to a client.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum Scope {
    Read,
    /// Change how conversations are displayed. Requires read.
    Organize,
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
    /// Return the spelling used on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Organize => "organize",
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

/// Permissions and optional project and account restrictions for a client.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Grant {
    pub client_id: String,
    pub scopes: Vec<String>,
    /// With an account restriction, null means only conversations without a project.
    pub project_id: Option<String>,
    /// When set, only conversations for this exact account are visible.
    pub account_id: Option<String>,
}

impl Grant {
    /// Check scope membership, including implicit owner and discovery permissions.
    pub fn allows(&self, scope: &str) -> bool {
        scope == "discover" || self.scopes.iter().any(|s| s == "admin" || s == scope)
    }

    /// No project or account filter. The operation still requires its own scope.
    pub fn unrestricted(&self) -> bool {
        self.project_id.is_none() && self.account_id.is_none()
    }

    /// Check a project resource. An account-only grant covers no projects.
    pub fn permits(&self, project: &str) -> bool {
        self.unrestricted() || self.project_id.as_deref() == Some(project)
    }

    /// An account grant matches the exact account and project pair, including
    /// the absence of a project. A project alone covers every thread in it.
    pub fn permits_thread(&self, project: Option<&str>, account: Option<&str>) -> bool {
        if self.unrestricted() {
            return true;
        }
        self.project_id.as_deref() == project
            && (self.account_id.is_none() || self.account_id.as_deref() == account)
    }
}

/// Request a new client token with explicit permissions.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Issue {
    pub request_id: String,
    /// At least one permission. Organize requires read. Owner authority cannot be delegated.
    #[schemars(length(min = 1))]
    #[serde(deserialize_with = "crate::input::names")]
    pub scopes: Vec<Scope>,
    /// Confirm the client may run commands with full host-user permissions.
    /// Required when granting terminal, otherwise omit.
    #[serde(default)]
    pub allow_host_shell: bool,
    /// Required for all checkout permissions. Restricted clients cannot read group settings.
    pub project_id: Option<String>,
    /// Use read, read with organize, or include run. Limit conversations to this account in the selected
    /// project, or only those without a project when projectId is omitted.
    /// This does not grant access to a provider's local subscription login.
    pub account_id: Option<String>,
}

/// Client identifier and secret bearer token returned by `client.issue`.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Issued {
    pub client_id: String,
    pub token: String,
}

/// Invalidate the token belonging to one client.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Revoke {
    pub request_id: String,
    pub client_id: String,
}
