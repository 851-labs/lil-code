//! Live operations addressed to one paired execution owner. The local owner
//! bearer stays on this device. The connection authenticates the other device.
use super::{Deserialize, JsonSchema, Serialize};

/// The existing command fields and the selected device share one JSON object.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Remote<T> {
    /// Select a different full member by deviceId. Never pass a URL or address.
    pub owner_id: String,
    // Reject unconsumed fields at this outer level, including a forged sender.
    #[serde(flatten)]
    pub command: T,
}
