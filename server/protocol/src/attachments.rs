//! Project attachments have no local path. Only attachment.read returns data.
use super::{Deserialize, JsonSchema, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum AttachmentMediaType {
    #[serde(rename = "text/plain")]
    Text,
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
}

model!(UploadAttachment {
    request_id: String,
    project_id: String,
    /// A display name with no directories, up to 120 UTF-8 bytes.
    #[schemars(length(min = 1, max = 120))]
    name: String,
    media_type: AttachmentMediaType,
    /// Standard padded base64. UTF-8 text up to 64 KiB or PNG/JPEG up to 512 KiB.
    #[schemars(length(min = 4, max = 699052))]
    data_base64: String
});
model!(ReadAttachment {
    #[schemars(length(min = 64, max = 64))]
    attachment_id: String
});

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AttachmentRef {
    pub attachment_id: String,
    pub project_id: String,
    /// Originating full device, independent of a thread's execution owner.
    pub owner_id: String,
    pub name: String,
    pub media_type: AttachmentMediaType,
    pub byte_length: usize,
}

model!(Attachment {
    attachment: AttachmentRef,
    data_base64: String
});
