//! Owner-local checkpoints and managed worktrees. Each restore targets one
//! file. The preview is the exact forward patch that would be undone.
use super::{Deserialize, FileChange, JsonSchema, Serialize};

model!(ManagedQuery {
    project_id: String,
    /// Narrow the list to one worktree for a fresh cleanup check.
    thread_id: Option<String>
});
model!(ManagedList { worktrees: Vec<ManagedTree> });
model!(ManagedTree {
    thread_id: String,
    base_commit: String,
    /// These threads share the managed checkout. All retain their transcripts.
    affected_thread_ids: Vec<String>,
    /// "clean", "busy", "changed" or "unavailable".
    state: String,
    /// Provided only when cleanup is currently safe.
    expected_state: Option<String>
});
model!(RemoveTree {
    request_id: String,
    project_id: String,
    thread_id: String,
    expected_state: String
});
model!(PreviewRestore {
    project_id: String,
    thread_id: String,
    turn_id: String,
    path: String
});
model!(RestorePreview {
    /// "replace", "recreate" or "remove".
    action: String,
    /// Revert the changes shown here. Staged content stays intact.
    change: FileChange,
    expected_state: String
});
model!(RestoreFile {
    request_id: String,
    project_id: String,
    thread_id: String,
    turn_id: String,
    path: String,
    expected_state: String
});
