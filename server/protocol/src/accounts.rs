//! Typed settings and account messages. A credential is accepted only on
//! the admin write path. Account reads and mutation receipts use Account.
use super::{Deserialize, JsonSchema, Serialize};
use std::collections::BTreeMap;

model!(SaveAccount {
    request_id: String,
    /// Omit to create. An update keeps the existing agent.
    account_id: Option<String>,
    name: String,
    /// fake, codex, opencode or claude. Codex and OpenCode support OpenAI API keys.
    agent: String,
    /// A portable API key. Omit to preserve the stored key.
    /// Fake profiles accept synthetic values for replication tests only.
    credential: Option<String>,
    /// Forget the key on every paired device while retaining the profile.
    #[serde(default)]
    clear_credential: bool,
});
model!(BindAccount {
    request_id: String,
    account_id: String,
    /// Select this machine's current managed CLI login or disconnect it.
    connected: bool,
});
model!(RemoveAccount {
    request_id: String,
    account_id: String
});

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CredentialStatus {
    ApiKey,
    LocalLogin,
    CredentialConflict,
    ReauthenticationRequired,
    NotRequired,
}

model!(Account {
    account_id: String,
    name: String,
    agent: String,
    provider: String,
    credential_status: CredentialStatus,
});
model!(Accounts { accounts: Vec<Account> });

model!(SetPreference {
    request_id: String,
    /// theme, defaultAgent, defaultModel, defaultAccountId or `shortcut.<action>`.
    key: String,
    /// Use null to reset this key. An omitted value is an error.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[schemars(schema_with = "nullable_value")]
    value: Option<String>,
});
model!(Preferences {
    theme: String,
    default_agent: Option<String>,
    default_model: Option<String>,
    default_account_id: Option<String>,
    shortcuts: BTreeMap<String,String>,
});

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
