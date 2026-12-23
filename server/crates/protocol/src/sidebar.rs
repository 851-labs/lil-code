//! Shared presentation of conversations. Client commands name a neighbor
//! rather than sending an index that may already be stale on another device.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Group conversations that are neither pinned, archived nor in a section.
#[derive(Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum Grouping {
    #[default]
    None,
    Project,
    Host,
}

/// Join the ordered IDs with the latest thread.list by threadId.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Sidebar {
    /// Use projectId for project and ownerId for host. Initially none.
    pub group_by: Grouping,
    /// Visible pins in display order, excluding archived conversations.
    pub pinned_thread_ids: Vec<String>,
    /// Display order, including empty sections.
    pub sections: Vec<Section>,
}

/// A named group independent of a conversation's execution owner or folder.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Section {
    pub section_id: String,
    pub name: String,
    /// Display order. Pinning or archiving hides membership until undone.
    pub thread_ids: Vec<String>,
}

/// Change the grouping preference across trusted devices.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct GroupThreads {
    pub request_id: String,
    #[serde(deserialize_with = "crate::input::name")]
    pub group_by: Grouping,
}

/// Append an empty section.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct CreateSection {
    pub request_id: String,
    /// A single line of up to 120 UTF-8 bytes, without surrounding whitespace.
    #[schemars(length(min = 1, max = 120))]
    pub name: String,
}

/// The stable identifier of the newly created section.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SectionId {
    pub section_id: String,
}

/// Rename a section in place.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct RenameSection {
    pub request_id: String,
    pub section_id: String,
    /// A single line of up to 120 UTF-8 bytes, without surrounding whitespace.
    #[schemars(length(min = 1, max = 120))]
    pub name: String,
}

/// Move a section relative to another section.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct MoveSection {
    pub request_id: String,
    pub section_id: String,
    /// Omit to move to the end. Refresh if the anchor no longer exists.
    pub before_section_id: Option<String>,
}

/// Delete a section and keep all its conversations.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct DeleteSection {
    pub request_id: String,
    pub section_id: String,
}

/// Move an unarchived conversation by visible IDs. A pin retains the
/// underlying section. Either other destination clears the pin.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[schemars(description = "")]
pub enum Placement {
    Section {
        section_id: String,
        /// Must be visible in this section. Omit to append.
        before_thread_id: Option<String>,
    },
    Pinned {
        /// Must be a visible pin. Omit to append.
        before_thread_id: Option<String>,
    },
    /// Unpin and remove section membership.
    Default {},
}
