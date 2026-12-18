//! Local checkout operations. Pass the state returned by a fresh inspection
//! to each write and refresh after success or a stale_git_state conflict.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Select a project or thread checkout for a Git inspection.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitQuery {
    pub project_id: String,
    /// Omit for the registered folder, or select a local thread's checkout.
    pub thread_id: Option<String>,
}

/// Index and working tree status for one path.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitFile {
    pub path: String,
    /// Git's single-letter staged status, or null if unchanged.
    pub index: Option<String>,
    /// Git's single-letter working status, including ? for an untracked file.
    pub worktree: Option<String>,
}

/// Reviewed checkout state, changed paths and staged patch.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitStatus {
    /// Pass as expectedState on every write. Bound to this checkout, HEAD, branch tips, index and dirty files.
    pub state: String,
    /// Null when HEAD is detached.
    pub branch: Option<String>,
    /// Null before the first commit.
    pub head: Option<String>,
    pub files: Vec<GitFile>,
    /// Full-index unified diff with binary patches, independent of unstaged edits.
    pub staged_patch: String,
    /// Incomplete or non-UTF-8 diffs cannot be committed through the API.
    pub truncated: bool,
    /// Writes are blocked by Git operations, conflicts, unsupported paths or a dirty content budget over 32 MiB.
    pub blocked: bool,
}

/// A local branch and the commit it points to.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitBranch {
    pub name: String,
    pub head: String,
}

/// Current checkout and local branch tips.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitBranches {
    pub branch: Option<String>,
    pub head: Option<String>,
    pub branches: Vec<GitBranch>,
}

/// Create or switch a local branch against a reviewed state.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitBranchChange {
    pub request_id: String,
    pub project_id: String,
    pub thread_id: Option<String>,
    pub expected_state: String,
    /// Exact local branch name. Creation starts at HEAD and does not switch.
    pub name: String,
}

/// Stage or unstage specific paths from the reviewed checkout.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitSelection {
    pub request_id: String,
    pub project_id: String,
    pub thread_id: Option<String>,
    pub expected_state: String,
    /// Literal relative filenames from git.status. No directories or globs.
    #[schemars(length(min = 1, max = 128))]
    pub paths: Vec<String>,
}

/// Commit the reviewed index with an explicit author and message.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitCommit {
    pub request_id: String,
    pub project_id: String,
    pub thread_id: Option<String>,
    /// Confirm the complete stagedPatch returned by git.status.
    pub expected_state: String,
    pub message: String,
    /// Also used for the committer. No local or global identity is inferred.
    pub author_name: String,
    pub author_email: String,
}

/// Identifier of the newly created commit.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GitCommitted {
    pub commit: String,
}
