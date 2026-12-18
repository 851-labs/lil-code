//! Pairing invitations and membership of a directly replicated device group.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Request a short-lived invitation to join the device group.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Invite {
    pub request_id: String,
}

/// A secret pairing code and an equivalent scannable QR image.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Invitation {
    /// Private five-minute bearer code. Do not log this or its QR.
    pub code: String,
    /// SVG encoding exactly the same code.
    pub qr_svg: String,
    /// Unix time in milliseconds.
    pub expires_at: u64,
}

/// Join a device group using a private invitation.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Join {
    pub request_id: String,
    pub code: String,
}

/// Revoke one member's access to future exchanges.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct RemoveDevice {
    pub request_id: String,
    pub device_id: String,
}

/// Direct address and last known synchronization time for a member.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Device {
    pub device_id: String,
    pub address: String,
    pub last_sync: Option<u64>,
}

/// Membership, founder and revocation state as seen by this device.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Devices {
    pub device_id: String,
    pub founder_id: String,
    pub devices: Vec<Device>,
    pub revoked: Vec<String>,
}
