//! Inspected project-local extension metadata. A reader must never treat a
//! declared tool, hook, or installer as permission to run that component.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The kind of extension described by a local manifest.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum ExtensionKind {
    Skill,
    Plugin,
}

/// Select a project's extensions.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ExtensionList {
    pub project_id: String,
}

/// Request the contents of one project-relative extension manifest.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ExtensionInspect {
    pub project_id: String,
    pub path: String,
}

/// Enable the exact version of an extension the owner reviewed.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ExtensionEnable {
    pub request_id: String,
    pub project_id: String,
    pub path: String,
    pub digest: String,
}

/// Withdraw approval for a project extension by manifest path.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ExtensionRevoke {
    pub request_id: String,
    pub project_id: String,
    pub path: String,
}

/// Public metadata and approval state of a skill or plugin.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Extension {
    pub kind: ExtensionKind,
    /// Manifest path relative to the project root.
    pub path: String,
    pub name: String,
    pub description: String,
    pub version: Option<String>,
    /// Tool permissions requested by skill frontmatter. No permissions are granted.
    pub requested_tools: Vec<String>,
    pub compatibility: Option<String>,
    /// Top-level plugin sections. Values can contain private settings and are omitted.
    pub components: Vec<String>,
    pub digest: String,
    pub enabled: bool,
}

/// Discovered project extensions and any stale approvals.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Extensions {
    pub entries: Vec<Extension>,
    /// The owner can revoke missing or modified files by their former paths.
    pub stale: Vec<String>,
    pub truncated: bool,
}

/// Inspected extension metadata and any visible skill instructions.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ExtensionContent {
    pub extension: Extension,
    /// Untrusted SKILL.md instructions. Plugins expose only metadata.
    pub instructions: Option<String>,
}
