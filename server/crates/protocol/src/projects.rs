//! Shared project identities and per-device directory bindings.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Register a local directory as a project on this device.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Register {
    pub request_id: String,
    pub path: String,
    pub name: Option<String>,
    #[serde(default)]
    pub trusted: bool,
}

/// Set a project's local directory and trust decision.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Bind {
    pub request_id: String,
    pub project_id: String,
    pub path: String,
    pub trusted: bool,
}

/// Change the name shared by all replicas of a project.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ProjectUpdate {
    pub request_id: String,
    pub project_id: String,
    pub name: String,
}

/// Shared project identity and name, independent of local paths.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Project {
    pub project_id: String,
    pub name: String,
}

/// Device-local directory and trust decision for a project.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Binding {
    pub path: String,
    pub trusted: bool,
}

/// A project with the current device's binding, if one exists.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ProjectView {
    pub project_id: String,
    pub name: String,
    pub path: Option<String>,
    pub trusted: bool,
}

/// Projects visible to the requesting client.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Projects {
    pub projects: Vec<ProjectView>,
}

/// Identifier returned when registering, binding or renaming a project.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ProjectId {
    pub project_id: String,
}
