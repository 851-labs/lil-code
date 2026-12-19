//! Project attachments have no local path. Only attachment.read returns data.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Content types accepted by the attachment API.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "")]
pub enum AttachmentMediaType {
    #[serde(rename = "text/plain")]
    Text,
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
}

/// Upload the bytes of one project attachment.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct UploadAttachment {
    pub request_id: String,
    pub project_id: String,
    /// A display name with no directories, up to 120 UTF-8 bytes.
    #[schemars(length(min = 1, max = 120))]
    pub name: String,
    #[serde(deserialize_with = "crate::input::name")]
    pub media_type: AttachmentMediaType,
    /// Standard padded base64. UTF-8 text up to 64 KiB or PNG/JPEG up to 512 KiB.
    #[schemars(length(min = 4, max = 699052))]
    pub data_base64: String,
}

/// Fetch the contents of a stored attachment by ID.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ReadAttachment {
    #[schemars(length(min = 64, max = 64))]
    pub attachment_id: String,
}

/// Attachment metadata embedded in a transcript item or upload receipt.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct AttachmentRef {
    pub attachment_id: String,
    pub project_id: String,
    /// Originating full device, independent of a thread's execution owner.
    pub owner_id: String,
    pub name: String,
    pub media_type: AttachmentMediaType,
    pub byte_length: usize,
}

/// A stored attachment and its encoded bytes.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Attachment {
    pub attachment: AttachmentRef,
    pub data_base64: String,
}
