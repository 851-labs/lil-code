//! Only fixed diagnostics cross the checkout boundary. Never attach a path,
//! a Git diagnostic, a remote URL or file content to a failure.
use std::fmt;

/// Result of a local project operation.
pub type Result<T> = std::result::Result<T, Error>;

/// A filesystem or Git failure with a stable, public-safe diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The requested name, revision, text or selection is invalid.
    Invalid(&'static str),
    /// The requested file does not exist.
    Missing,
    /// A descriptor or file type violated the access policy.
    Forbidden,
    /// An internal failure occurred. The operation may need reconciliation.
    Internal,
    /// Another writer holds the required lock.
    Busy,
    /// The registered directory is missing or its identity changed.
    CheckoutUnavailable,
    /// The file cannot be opened or exchanged safely.
    FileUnavailable,
    /// The selected file revision is stale.
    FileChanged,
    /// An exchange conflicted with another writer. Keep the recovery copy.
    FileRecovery,
    /// A file save may have reached the filesystem.
    FileUncertain,
    /// A protected path or alias would enter a review.
    ProtectedFile,
    /// Git could not safely complete a bounded local operation.
    GitUnavailable,
    /// An index, file or ref may have changed before Git failed.
    GitUncertain,
    /// The repository specifies hooks, filters or configuration includes.
    UnsafeGitConfig,
    /// The repository relies on unsupported Git features.
    UnsupportedGitConfig,
    /// There is no repository at this checkout root.
    NotGit,
    /// Unresolved operations or files block an index or ref write.
    GitBlocked,
    /// The Git state no longer matches the review.
    StaleGitState,
    /// The staged patch is incomplete or empty.
    ReviewRequired,
    /// The requested branch already exists.
    BranchExists,
    /// There is no commit to branch from.
    UnbornBranch,
    /// Switching would risk uncommitted changes.
    DirtyCheckout,
    /// Git refused a safe branch switch.
    SwitchFailed,
    /// Git failed to create the detached worktree.
    WorktreeFailed,
    /// An exclusive worktree directory could not be reserved.
    WorktreeDestination,
    /// A managed worktree could not be verified.
    WorktreeUnavailable,
    /// Removal started but could not be confirmed.
    WorktreeUncertain,
    /// The worktree may contain unpreserved local work.
    WorktreeChanged,
    /// The checkout no longer matches the preview.
    StaleState,
    /// The checkpoint cannot prove a complete restoration.
    RestoreUnavailable,
    /// An undo conflicted with an external edit. Keep the recovery copy.
    RestoreConflict,
    /// The configured or resolved remote differs from the selected origin.
    RepositoryMismatch,
    /// The branch or commit no longer matches the expected head.
    StaleHead,
}

impl Error {
    /// Stable failure code used in the public protocol.
    pub fn code(self) -> &'static str {
        self.details().0
    }

    /// A diagnostic safe to show to the client.
    pub fn message(self) -> &'static str {
        self.details().1
    }

    fn details(self) -> (&'static str, &'static str) {
        match self {
            Self::Invalid(message) => ("invalid_params", message),
            Self::Missing => ("not_found", "No matching resource"),
            Self::Forbidden => ("forbidden", "This client cannot perform that operation"),
            Self::Internal => ("internal", "Server could not complete the operation"),
            Self::Busy => ("busy", "A turn or another writer is already active"),
            Self::CheckoutUnavailable => (
                "checkout_unavailable",
                "Restore or bind the project directory first",
            ),
            Self::FileUnavailable => ("file_unavailable", "Cannot access this file safely"),
            Self::FileChanged => ("file_changed", "Read the file again before saving"),
            Self::FileRecovery => (
                "file_recovery",
                "Concurrent save. Inspect the file and hidden .lil-code backup",
            ),
            Self::FileUncertain => (
                "file_uncertain",
                "Save may have changed the file. Read it again and inspect any .lil-code backup before saving",
            ),
            Self::ProtectedFile => ("protected_file", "Review protected paths locally"),
            Self::GitUnavailable => ("git_unavailable", "Could not inspect this checkout safely"),
            Self::GitUncertain => (
                "git_uncertain",
                "The Git change may have succeeded. Refresh git.status before continuing",
            ),
            Self::UnsafeGitConfig => (
                "unsupported_git_config",
                "Checkout uses configured hook commands, custom filters or config includes",
            ),
            Self::UnsupportedGitConfig => (
                "unsupported_git_config",
                "Unsupported checkout configuration",
            ),
            Self::NotGit => ("not_git", "A Git checkout root is required"),
            Self::GitBlocked => (
                "git_blocked",
                "Resolve pending Git operations, conflicts or unsupported files locally",
            ),
            Self::StaleGitState => (
                "stale_git_state",
                "Checkout changed. Refresh git.status and review again",
            ),
            Self::ReviewRequired => (
                "review_required",
                "Review a complete, nonempty staged patch first",
            ),
            Self::BranchExists => ("branch_exists", "Branch already exists"),
            Self::UnbornBranch => ("unborn_branch", "Create the initial commit first"),
            Self::DirtyCheckout => (
                "dirty_checkout",
                "Switch branches only from a clean checkout",
            ),
            Self::SwitchFailed => (
                "switch_failed",
                "Git could not switch without overwriting files or another worktree",
            ),
            Self::WorktreeFailed => ("worktree_failed", "Git could not prepare the worktree"),
            Self::WorktreeDestination => (
                "worktree_unavailable",
                "Worktree path already exists or is inaccessible",
            ),
            Self::WorktreeUnavailable => (
                "worktree_unavailable",
                "Cannot verify this managed worktree",
            ),
            Self::WorktreeUncertain => (
                "worktree_uncertain",
                "This worktree may have been removed. Refresh worktree.list before continuing",
            ),
            Self::WorktreeChanged => (
                "worktree_changed",
                "Keep this worktree until its files, commits and Git state have been reviewed",
            ),
            Self::StaleState => ("stale_state", "Checkout changed. Get a new preview"),
            Self::RestoreUnavailable => (
                "restore_unavailable",
                "No verified complete text checkpoint for this file",
            ),
            Self::RestoreConflict => (
                "restore_conflict",
                "Check the file and any retained .lil-restore copy before continuing",
            ),
            Self::RepositoryMismatch => {
                ("repository_mismatch", "Expected one matching GitHub origin")
            }
            Self::StaleHead => (
                "stale_head",
                "Refresh and review the local and published branch commits",
            ),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Error {}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Internal
    }
}

impl From<Error> for lil_code_protocol::error::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Invalid(message) => Self::invalid(message),
            Error::Missing => Self::missing(),
            Error::Forbidden => Self::forbidden(),
            Error::Internal => Self::internal(),
            conflict => Self::conflict(conflict.code(), conflict.message()),
        }
    }
}
