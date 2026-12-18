//! Saved reviews of the file changes observed during a turn.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Select the saved file changes from a turn.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Review {
    pub thread_id: String,
    pub turn_id: Option<String>,
}

/// Saved file changes and the limits of the captured review.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Patch {
    pub thread_id: String,
    pub turn_id: String,
    pub owner_id: String,
    pub files: Vec<FileChange>,
    /// Files already dirty at turn start that changed again.
    pub preexisting: Vec<String>,
    /// True if protected filenames were excluded from the review.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub omitted: bool,
    /// False means review was unavailable. Do not display a clean checkout.
    pub available: bool,
}

/// A file's status and patch in a saved review.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct FileChange {
    pub path: String,
    pub status: String,
    pub patch: String,
    pub truncated: bool,
}
