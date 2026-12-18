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
