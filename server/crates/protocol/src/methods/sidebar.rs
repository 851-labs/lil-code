//! Organization shared by a profile's trusted devices.

use super::{Method, Permission::Scoped};
use crate::{
    Ack, CreateSection, DeleteSection, Empty, GroupThreads, MoveSection, RenameSection, Scope,
    SectionId, Sidebar,
};
use serde_json::json;

pub const SIDEBAR_READ: Method<Empty, Sidebar> = Method::query(
    "sidebar.read",
    Scoped(Scope::Read),
    "Read ordered pins, sections and grouping with an unfiltered reader",
    || json!({}),
);

pub const SIDEBAR_GROUP: Method<GroupThreads, Ack> = Method::mutation(
    "sidebar.group",
    Scoped(Scope::Organize),
    "Group remaining conversations with an unfiltered organizer",
    || json!({"requestId":"group-1","groupBy":"project"}),
);

pub const SECTION_CREATE: Method<CreateSection, SectionId> = Method::mutation(
    "section.create",
    Scoped(Scope::Organize),
    "Append an empty section with an unfiltered organizer",
    || json!({"requestId":"section-1","name":"Work"}),
);

pub const SECTION_RENAME: Method<RenameSection, Ack> = Method::mutation(
    "section.rename",
    Scoped(Scope::Organize),
    "Rename a shared section with an unfiltered organizer",
    || json!({"requestId":"rename-1","sectionId":"s1","name":"Review"}),
);

pub const SECTION_MOVE: Method<MoveSection, Ack> = Method::mutation(
    "section.move",
    Scoped(Scope::Organize),
    "Reorder sections with an unfiltered organizer",
    || json!({"requestId":"move-1","sectionId":"s1","beforeSectionId":"s2"}),
);

pub const SECTION_DELETE: Method<DeleteSection, Ack> = Method::mutation(
    "section.delete",
    Scoped(Scope::Organize),
    "Remove a section with an unfiltered organizer and keep all conversations",
    || json!({"requestId":"delete-1","sectionId":"s1"}),
);
