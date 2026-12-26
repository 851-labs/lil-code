//! Uploads and signed records use the same attachment identity. A turn's
//! item may arrive before its files, so its references need independent checks.

use super::{invalid, media};
use crate::error::{Error, Result};
use miso_protocol::{
    Attachment, AttachmentMediaType as Media, AttachmentRef, Entry, Role, UploadAttachment,
};
use uuid::Uuid;

pub(super) const MAX_FILES: usize = 4;
const MAX_TURN: usize = 768 * 1024;
const MAX_TURN_TEXT: usize = 128 * 1024;

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && name.trim() == name
        && !matches!(name, "." | "..")
        && !name.chars().any(disallowed_name_char)
}

fn disallowed_name_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '/' | '\\' | ':')
        // Invisible characters, line separators and directional overrides.
        || matches!(
            c,
            '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
        )
}

pub(super) fn from_upload(
    owner_id: String,
    input: UploadAttachment,
    bytes: &[u8],
) -> Result<Attachment> {
    media::validate(input.media_type, bytes)?;
    let mut attachment = AttachmentRef {
        attachment_id: String::new(),
        project_id: input.project_id,
        owner_id,
        name: input.name,
        media_type: input.media_type,
        byte_length: bytes.len(),
    };
    attachment.attachment_id = content_id(&attachment, bytes)?;
    if !valid_ref(&attachment) {
        return Err(invalid());
    }
    Ok(Attachment {
        attachment,
        data_base64: input.data_base64,
    })
}

// The name, project and signer are part of the identity. Matching bytes in
// another project's history cannot be turned into a reference to this file.
pub(super) fn content_id(meta: &AttachmentRef, bytes: &[u8]) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    hash.update(&serde_json::to_vec(&(
        "lil-code/attachment/1",
        &meta.owner_id,
        &meta.project_id,
        &meta.name,
        meta.media_type,
    ))?);
    hash.update(bytes);
    Ok(hash.finalize().to_hex().to_string())
}

pub(super) fn valid_hash(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_ref(meta: &AttachmentRef) -> bool {
    valid_hash(&meta.attachment_id)
        && valid_hash(&meta.owner_id)
        && Uuid::parse_str(&meta.project_id).is_ok_and(|id| id.to_string() == meta.project_id)
        && valid_name(&meta.name)
        && (1..=media::limit(meta.media_type)).contains(&meta.byte_length)
}

// Called for every untrusted, signed attachment before its page is committed.
pub(crate) fn validate_record(id: &str, writer: &str, body: &str) -> Result<()> {
    let file: Attachment = serde_json::from_str(body).map_err(|_| invalid())?;
    let meta = &file.attachment;
    if !valid_ref(meta) || meta.attachment_id != id || meta.owner_id != writer {
        return Err(invalid());
    }
    let bytes = media::decode(meta.media_type, &file.data_base64)?;
    if meta.byte_length != bytes.len() || content_id(meta, &bytes)? != id {
        return Err(invalid());
    }
    media::validate(meta.media_type, &bytes)
}

pub(super) fn check_refs(files: &[AttachmentRef]) -> Result<()> {
    let Some(first) = files.first() else {
        return Ok(());
    };
    if files.len() > MAX_FILES {
        return Err(invalid());
    }
    let mut total = 0;
    let mut text = 0;
    for (index, file) in files.iter().enumerate() {
        if !valid_ref(file) || file.project_id != first.project_id {
            return Err(invalid());
        }
        // At most four references. Compare against the preceding IDs in place.
        if files
            .iter()
            .take(index)
            .any(|other| other.attachment_id == file.attachment_id)
        {
            return Err(invalid());
        }
        total += file.byte_length;
        if file.media_type == Media::Text {
            text += file.byte_length;
        }
    }
    if total > MAX_TURN || text > MAX_TURN_TEXT {
        return Err(Error::invalid("Turn exceeds attachment budget"));
    }
    Ok(())
}

pub(crate) fn validate_entry(entry: &Entry) -> Result<()> {
    let Some(item) = entry.message() else {
        return Ok(());
    };
    if !item.attachments.is_empty() && (item.role != Role::User || entry.position != 1) {
        return Err(invalid());
    }
    check_refs(&item.attachments)
}
