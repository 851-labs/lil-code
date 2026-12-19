//! Live operations addressed to one paired execution owner. The local owner
//! bearer stays on this device. The connection authenticates the other device.

use crate::Approval;
use schemars::JsonSchema;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeOwned, Error},
};
use serde_json::Value;

/// The existing command fields and the selected device share one JSON object.
#[derive(Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(deny_unknown_fields)]
pub struct Remote<T> {
    /// Select a different full member by deviceId. Never pass a URL or address.
    pub owner_id: String,
    #[serde(flatten)]
    pub command: T,
}

// Serde flatten can swallow unknown fields, even when the inner command
// denies them. Pass the whole remainder through the normal strict decoder.
impl<'de, T: DeserializeOwned> Deserialize<'de> for Remote<T> {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let mut fields = serde_json::Map::deserialize(input)?;
        let Some(Value::String(owner_id)) = fields.remove("ownerId") else {
            return Err(D::Error::custom("Missing ownerId"));
        };
        let command = serde_json::from_value(Value::Object(fields)).map_err(D::Error::custom)?;
        Ok(Self { owner_id, command })
    }
}

/// Request active approvals for a thread from its execution owner.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ListApprovals {
    pub thread_id: String,
}

/// Current approval requests returned by a paired owner.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct LiveApprovals {
    pub owner_id: String,
    /// Live, unexpired actions on this owner. Never cache these as grants.
    pub pending: Vec<Approval>,
}

/// Ask a paired Linux owner to start its official provider CLI login.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct StartLogin {
    pub request_id: String,
    /// A different, fully paired device.
    pub owner_id: String,
    /// The shared Codex or Claude account. A portable key is not allowed.
    pub account_id: String,
}

/// Safe to persist as a write receipt. Also the request for remote.login.read.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct LoginId {
    pub login_id: String,
}

/// Cancel a sign-in before its one-time browser return is sent to the owner.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct CancelLogin {
    pub request_id: String,
    pub login_id: String,
}

/// This state is transient. A lost controller cannot replay a callback.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum LoginState {
    Starting,
    Waiting,
    Verifying,
    Connected,
    Cancelled,
    Expired,
    Failed,
}

/// Read only from the initiating device. Never persist the launch URL.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct LoginStatus {
    pub login_id: String,
    pub owner_id: String,
    pub account_id: String,
    pub agent: String,
    pub state: LoginState,
    /// One-use loopback URL on this controller while waiting for authorization.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_url: Option<String>,
    /// A stable failure code. Never contains provider output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
