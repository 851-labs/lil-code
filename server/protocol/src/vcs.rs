//! Local checkout operations. Pass the state returned by a fresh inspection
//! to each write and refresh after success or a stale_git_state conflict.
use super::{Deserialize, JsonSchema, Serialize};

model!(GitQuery {
    project_id: String,
    /// Omit for the registered folder, or select a local thread's checkout.
    thread_id: Option<String>
});
model!(GitFile {
    path: String,
    /// Git's single-letter staged status, or null if unchanged.
    index: Option<String>,
    /// Git's single-letter working status, including ? for an untracked file.
    worktree: Option<String>
});
model!(GitStatus {
    /// Pass as expectedState on every write. Bound to this checkout, HEAD, branch tips, index and dirty files.
    state: String,
    /// Null when HEAD is detached.
    branch: Option<String>,
    /// Null before the first commit.
    head: Option<String>,
    files: Vec<GitFile>,
    /// Full-index unified diff with binary patches, independent of unstaged edits.
    staged_patch: String,
    /// Incomplete or non-UTF-8 diffs cannot be committed through the API.
    truncated: bool,
    /// Writes are blocked by Git operations, conflicts, unsupported paths or a dirty content budget over 32 MiB.
    blocked: bool
});
model!(GitBranch {
    name: String,
    head: String
});
model!(GitBranches {
    branch: Option<String>,
    head: Option<String>,
    branches: Vec<GitBranch>
});
model!(GitBranchChange {
    request_id: String,
    project_id: String,
    thread_id: Option<String>,
    expected_state: String,
    /// Exact local branch name. Creation starts at HEAD and does not switch.
    name: String
});
model!(GitSelection {
    request_id: String,
    project_id: String,
    thread_id: Option<String>,
    expected_state: String,
    /// Literal relative filenames from git.status. No directories or globs.
    #[schemars(length(min=1,max=128))]
    paths: Vec<String>
});
model!(GitCommit {
    request_id: String,
    project_id: String,
    thread_id: Option<String>,
    /// Confirm the complete stagedPatch returned by git.status.
    expected_state: String,
    message: String,
    /// Also used for the committer. No local or global identity is inferred.
    author_name: String,
    author_email: String
});
model!(GitCommitted { commit: String });
