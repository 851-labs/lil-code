//! Typed settings and account messages. A credential is accepted only on
//! the admin write path. Account reads and mutation receipts use Account.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Create or update a named account and optionally supply a portable key.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SaveAccount {
    pub request_id: String,
    /// Omit to create. An update keeps the existing agent.
    pub account_id: Option<String>,
    pub name: String,
    /// fake, codex, opencode or claude. Codex and OpenCode support OpenAI API keys.
    pub agent: String,
    /// A portable API key. Omit to preserve the stored key.
    /// Fake profiles accept synthetic values for replication tests only.
    pub credential: Option<String>,
    /// Forget the key on every paired device while retaining the profile.
    #[serde(default)]
    pub clear_credential: bool,
}

/// Connect or disconnect this device's managed provider login.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct BindAccount {
    pub request_id: String,
    pub account_id: String,
    /// Select this machine's current managed CLI login or disconnect it.
    pub connected: bool,
}

/// Retire an account and its portable credential across the group.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct RemoveAccount {
    pub request_id: String,
    pub account_id: String,
}

/// How a named account can authenticate on the current device.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum CredentialStatus {
    ApiKey,
    LocalLogin,
    CredentialConflict,
    ReauthenticationRequired,
    NotRequired,
}

/// Public account metadata with no credential material.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Account {
    pub account_id: String,
    pub name: String,
    pub agent: String,
    pub provider: String,
    pub credential_status: CredentialStatus,
}

/// Named accounts and their local credential status.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Accounts {
    pub accounts: Vec<Account>,
}

/// Set or reset one shared preference or keyboard shortcut.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SetPreference {
    pub request_id: String,
    /// theme, defaultAgent, defaultModel, defaultAccountId or `shortcut.<action>`.
    pub key: String,
    /// Use null to reset this key. An omitted value is an error.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[schemars(schema_with = "nullable_value")]
    pub value: Option<String>,
}

/// The current shared defaults, appearance and keyboard shortcuts.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Preferences {
    pub theme: String,
    pub default_agent: Option<String>,
    pub default_model: Option<String>,
    pub default_account_id: Option<String>,
    pub shortcuts: BTreeMap<String, String>,
}

// Omitted and explicit null have different meanings in this command.
fn nullable_value(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    generator.subschema_for::<Option<String>>()
}

#[cfg(test)]
#[test]
fn preference_reset_is_required_but_nullable() {
    let schema = schemars::schema_for!(SetPreference).to_value();
    assert!(
        schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "value")
    );
    assert!(
        schema["properties"]["value"]["type"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "null")
    );
}
