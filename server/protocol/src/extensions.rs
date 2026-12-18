//! Inspected project-local extension metadata. A reader must never treat a
//! declared tool, hook, or installer as permission to run that component.
use super::{Deserialize, JsonSchema, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ExtensionKind {
    Skill,
    Plugin,
}

model!(ExtensionList { project_id: String });
model!(ExtensionInspect {
    project_id: String,
    path: String
});
model!(ExtensionEnable {
    request_id: String,
    project_id: String,
    path: String,
    digest: String
});
model!(ExtensionRevoke {
    request_id: String,
    project_id: String,
    path: String
});
model!(Extension {
    kind:ExtensionKind,
    /// Manifest path relative to the project root.
    path:String,
    name:String,
    description:String,
    version:Option<String>,
    /// Tool permissions requested by skill frontmatter. No permissions are granted.
    requested_tools:Vec<String>,
    compatibility:Option<String>,
    /// Top-level plugin sections. Values can contain private settings and are omitted.
    components:Vec<String>,
    digest:String,
    enabled:bool,
});
model!(Extensions {
    entries:Vec<Extension>,
    /// The owner can revoke missing or modified files by their former paths.
    stale:Vec<String>,
    truncated:bool,
});
model!(ExtensionContent {
    extension:Extension,
    /// Untrusted SKILL.md instructions. Plugins expose only metadata.
    instructions:Option<String>,
});
