//! Owner-local checkpoints and managed worktrees. Each restore targets one
//! file. The preview is the exact forward patch that would be undone.

use crate::FileChange;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Find managed worktrees for a project or a particular thread.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ManagedQuery {
    pub project_id: String,
    /// Narrow the list to one worktree for a fresh cleanup check.
    pub thread_id: Option<String>,
}

/// Managed worktrees matching the query.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ManagedList {
    pub worktrees: Vec<ManagedTree>,
}

/// Checkout state and affected threads for a managed worktree.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ManagedTree {
    pub thread_id: String,
    pub base_commit: String,
    /// These threads share the managed checkout. All retain their transcripts.
    pub affected_thread_ids: Vec<String>,
    /// "clean", "busy", "changed" or "unavailable".
    pub state: String,
    /// Provided only when cleanup is currently safe.
    pub expected_state: Option<String>,
}

/// Remove a managed worktree after checking its reviewed state.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct RemoveTree {
    pub request_id: String,
    pub project_id: String,
    pub thread_id: String,
    pub expected_state: String,
}

/// Preview a single file change that can be undone.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct PreviewRestore {
    pub project_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub path: String,
}

/// A proposed restoration and the state required to apply it.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct RestorePreview {
    /// "replace", "recreate" or "remove".
    pub action: String,
    /// Revert the changes shown here. Staged content stays intact.
    pub change: FileChange,
    pub expected_state: String,
}

/// Restore a file only if its state still matches the preview.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct RestoreFile {
    pub request_id: String,
    pub project_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub path: String,
    pub expected_state: String,
}
