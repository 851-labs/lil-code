//! Immutable, project-bound inputs. Bytes stay in SQLCipher and on signed
//! replica pages. Never accept client paths, file URLs or network URLs.
use crate::{
    Change,
    api::Call,
    db::Db,
    error::{Error, Result},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use lil_code_protocol::{
    Attachment, AttachmentMediaType as Media, AttachmentRef, Item, Project, ReadAttachment, Thread,
    UploadAttachment,
};
use rusqlite::{OptionalExtension, params};
use std::io::Cursor;
use uuid::Uuid;
use zeroize::Zeroizing;
use zune_jpeg::{JpegDecoder, zune_core::options::DecoderOptions};

const KIND: &str = "attachment";
const MAX_FILES: usize = 4;
const MAX_TEXT: usize = 64 * 1024;
const MAX_IMAGE: usize = 512 * 1024;
const MAX_SIDE: u32 = 2048;
const MAX_TURN: usize = 768 * 1024;
const MAX_TURN_TEXT: usize = 128 * 1024;

fn invalid() -> Error {
    Error::invalid("Invalid or oversized attachment")
}

fn limit(media: Media) -> usize {
    match media {
        Media::Text => MAX_TEXT,
        Media::Png | Media::Jpeg => MAX_IMAGE,
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && name.trim() == name
        && !matches!(name, "." | "..")
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(c, '/' | '\\' | ':' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
}

fn decode(media: Media, encoded: &str) -> Result<Zeroizing<Vec<u8>>> {
    let max = limit(media);
    if encoded.is_empty() || encoded.len() > max.div_ceil(3) * 4 {
        return Err(invalid());
    }
    let data = Zeroizing::new(STANDARD.decode(encoded).map_err(|_| invalid())?);
    if data.is_empty() || data.len() > max {
        return Err(invalid());
    }
    Ok(data)
}

fn validate_bytes(media: Media, bytes: &[u8]) -> Result<()> {
    match media {
        Media::Text => {
            let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
            if text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(invalid());
            }
        }
        Media::Png => {
            // Check the IHDR before allocating output. Decode all rows and
            // require a real IEND. Do not expand embedded text or ICC profiles.
            let mut options = png::DecodeOptions::default();
            options.set_ignore_checksums(false);
            options.set_skip_ancillary_crc_failures(false);
            options.set_ignore_text_chunk(true);
            options.set_ignore_iccp_chunk(true);
            let mut stream = Cursor::new(bytes);
            let mut decoder = png::Decoder::new_with_options(&mut stream, options);
            decoder.set_limits(png::Limits {
                bytes: 8 * 1024 * 1024,
            });
            let header = decoder.read_header_info().map_err(|_| invalid())?;
            if header.width > MAX_SIDE || header.height > MAX_SIDE {
                return Err(invalid());
            }
            let mut reader = decoder.read_info().map_err(|_| invalid())?;
            if reader.info().animation_control.is_some() {
                return Err(invalid());
            }
            while reader.next_row().map_err(|_| invalid())?.is_some() {}
            reader.finish().map_err(|_| invalid())?;
            if stream.position() != bytes.len() as u64 {
                return Err(invalid());
            }
        }
        Media::Jpeg => {
            if !bytes.starts_with(&[0xff, 0xd8]) || !bytes.ends_with(&[0xff, 0xd9]) {
                return Err(invalid());
            }
            let options = DecoderOptions::default()
                .set_strict_mode(true)
                .set_max_width(MAX_SIDE as usize)
                .set_max_height(MAX_SIDE as usize)
                .jpeg_set_max_scans(32);
            JpegDecoder::new_with_options(Cursor::new(bytes), options)
                .decode()
                .map_err(|_| invalid())?;
        }
    }
    Ok(())
}

// The name, project and signer are part of the identity. Matching bytes in
// another project's history cannot be turned into a reference to this file.
fn content_id(meta: &AttachmentRef, bytes: &[u8]) -> Result<String> {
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

fn valid_hash(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_ref(meta: &AttachmentRef) -> bool {
    valid_hash(&meta.attachment_id)
        && valid_hash(&meta.owner_id)
        && Uuid::parse_str(&meta.project_id).is_ok_and(|id| id.to_string() == meta.project_id)
        && valid_name(&meta.name)
        && (1..=limit(meta.media_type)).contains(&meta.byte_length)
}

// Called for every untrusted, signed attachment before its page is committed.
pub(crate) fn validate_record(id: &str, writer: &str, body: &str) -> Result<()> {
    let file: Attachment = serde_json::from_str(body).map_err(|_| invalid())?;
    let meta = &file.attachment;
    if !valid_ref(meta) || meta.attachment_id != id || meta.owner_id != writer {
        return Err(invalid());
    }
    let bytes = decode(meta.media_type, &file.data_base64)?;
    if meta.byte_length != bytes.len() || content_id(meta, &bytes)? != id {
        return Err(invalid());
    }
    validate_bytes(meta.media_type, &bytes)
}

fn check_refs(files: &[AttachmentRef]) -> Result<()> {
    let mut total = 0;
    let mut text = 0;
    for (index, file) in files.iter().enumerate() {
        if index >= MAX_FILES
            || !valid_ref(file)
            || files[..index]
                .iter()
                .any(|old| old.attachment_id == file.attachment_id)
            || file.project_id != files[0].project_id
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

pub(crate) fn validate_item(item: &Item) -> Result<()> {
    if !item.attachments.is_empty() && (item.role != "user" || item.position != 1) {
        return Err(invalid());
    }
    check_refs(&item.attachments)
}

// Attachment and item rows may be delivered on separate pages. Resolve
// metadata from the signed file before exposing it, regardless of page order.
pub(crate) fn resolve_history(db: &Db, thread: &Thread, items: &mut [Item]) -> Result<()> {
    for item in items.iter_mut().filter(|i| !i.attachments.is_empty()) {
        let mut found = Vec::new();
        for meta in std::mem::take(&mut item.attachments) {
            if meta.project_id != thread.project_id {
                continue;
            }
            let raw: Option<String> = db.conn.query_row(
                "SELECT json_extract(body,'$.attachment') FROM records WHERE kind='attachment' AND id=? AND writer=?",
                [&meta.attachment_id, &meta.owner_id], |r| r.get(0)
            ).optional()?;
            if let Some(raw) = raw
                && serde_json::from_str::<AttachmentRef>(&raw)? == meta
            {
                found.push(meta);
            }
        }
        item.attachments = found;
    }
    Ok(())
}

// Compare inside SQLCipher so checking an upload never copies the active
// account credentials into a client-facing object. Check again after rotation.
fn check_private(db: &Db, name: &str, bytes: &[u8]) -> Result<()> {
    let matches: bool = db.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM records WHERE kind='account' AND id LIKE 'credential:%'
         AND body!='null' AND (instr(?1,json_extract(body,'$.credential'))>0
         OR instr(?2,CAST(json_extract(body,'$.credential') AS BLOB))>0))",
        params![name, bytes],
        |row| row.get(0),
    )?;
    if matches {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) struct Inputs {
    pub refs: Vec<AttachmentRef>,
    pub prompt: String,
    pub image_urls: Vec<String>,
}

impl Call<'_> {
    pub(crate) fn upload_attachment(&mut self, p: UploadAttachment) -> Result<AttachmentRef> {
        if !self.grant.permits(&p.project_id) {
            return Err(Error::forbidden());
        }
        self.db.get::<Project>("project", &p.project_id)?;
        if !valid_name(&p.name) {
            return Err(invalid());
        }
        let bytes = decode(p.media_type, &p.data_base64)?;
        check_private(self.db, &p.name, &bytes)?;
        validate_bytes(p.media_type, &bytes)?;
        let mut meta = AttachmentRef {
            attachment_id: String::new(),
            project_id: p.project_id,
            owner_id: self.db.id(),
            name: p.name,
            media_type: p.media_type,
            byte_length: bytes.len(),
        };
        meta.attachment_id = content_id(&meta, &bytes)?;
        if !valid_ref(&meta) {
            return Err(invalid());
        }
        let id = &meta.attachment_id;
        let exists: bool = self.db.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE kind='attachment' AND id=?)",
            [id],
            |row| row.get(0),
        )?;
        if !exists {
            self.db.put(
                KIND,
                id,
                &Attachment {
                    attachment: meta.clone(),
                    data_base64: p.data_base64,
                },
            )?;
            self.changed = Some(Change::Project(meta.project_id.clone()));
        }
        // A run-only client can supply its own uploads without acquiring read
        // access to the project's other files. This capability is device-local.
        if !self.grant.allows("read") {
            self.db
                .remember("upload", &format!("{}:{id}", self.grant.client_id), &true)?;
        }
        Ok(meta)
    }

    fn attachment(&self, id: &str, turn_project: Option<&str>) -> Result<Attachment> {
        if !valid_hash(id) {
            return Err(invalid());
        }
        // A full member can use replicated input on a paired turn. The
        // device-local upload marker still limits ordinary run-only clients.
        if !self.grant.allows("read") {
            if turn_project.is_none() {
                return Err(Error::forbidden());
            }
            if !self.grant.allows("pairedRun")
                && !self
                    .db
                    .local::<bool>("upload", &format!("{}:{id}", self.grant.client_id))?
                    .unwrap_or_default()
            {
                return Err(Error::forbidden());
            }
        }
        let file: Attachment = self.db.get(KIND, id)?;
        if !self.grant.permits(&file.attachment.project_id)
            || turn_project.is_some_and(|project| project != file.attachment.project_id)
        {
            return Err(Error::forbidden());
        }
        Ok(file)
    }

    pub(crate) fn read_attachment(&self, p: ReadAttachment) -> Result<Attachment> {
        let file = self.attachment(&p.attachment_id, None)?;
        let bytes = decode(file.attachment.media_type, &file.data_base64)?;
        check_private(self.db, &file.attachment.name, &bytes)?;
        Ok(file)
    }

    pub(crate) fn inputs(
        &self,
        thread: &Thread,
        ids: Vec<String>,
        mut prompt: String,
    ) -> Result<Inputs> {
        if ids.len() > MAX_FILES {
            return Err(invalid());
        }
        let mut refs = Vec::new();
        let mut image_urls = Vec::new();
        for id in ids {
            let file = self.attachment(&id, Some(&thread.project_id))?;
            let meta = file.attachment;
            let bytes = decode(meta.media_type, &file.data_base64)?;
            check_private(self.db, &meta.name, &bytes)?;
            match meta.media_type {
                Media::Text => {
                    let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
                    prompt.push_str(&format!("\n\n[Text attachment: {}]\n", meta.name));
                    prompt.push_str(text);
                }
                Media::Png | Media::Jpeg => {
                    if thread.agent != "codex" {
                        return Err(Error::invalid("Image input requires Codex"));
                    }
                    let mime = if meta.media_type == Media::Png {
                        "image/png"
                    } else {
                        "image/jpeg"
                    };
                    image_urls.push(format!("data:{mime};base64,{}", file.data_base64));
                }
            }
            refs.push(meta);
        }
        check_refs(&refs)?;
        Ok(Inputs {
            refs,
            prompt,
            image_urls,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{replica, uid};
    use serde_json::json;
    use std::collections::BTreeSet;

    fn file(db: &Db, project: &str, bytes: &[u8]) -> Attachment {
        let mut attachment = AttachmentRef {
            attachment_id: String::new(),
            project_id: project.into(),
            owner_id: db.id(),
            name: "data.txt".into(),
            media_type: Media::Text,
            byte_length: bytes.len(),
        };
        attachment.attachment_id = content_id(&attachment, bytes).unwrap();
        Attachment {
            attachment,
            data_base64: STANDARD.encode(bytes),
        }
    }

    #[test]
    fn signed_but_invalid_files_cannot_commit_a_replica_page() {
        let root = tempfile::tempdir().unwrap();
        let a = Db::open(&root.path().join("a"), "attachment fixture").unwrap();
        let b = Db::open(&root.path().join("b"), "attachment fixture").unwrap();
        let allowed = replica::Authority {
            founder: &a.id(),
            active: BTreeSet::from([a.id(), b.id()]),
            removed: &BTreeSet::new(),
        };
        let p = uid();
        a.put("project", &p, &json!({"projectId":p,"name":"Sample"}))
            .unwrap();
        let original = file(&a, &p, b"demo");
        let id = &original.attachment.attachment_id;
        let mut bad = serde_json::to_value(&original).unwrap();
        for (field, replacement) in [
            ("ownerId", json!(b.id())),
            ("projectId", json!(uid())),
            ("byteLength", json!(10)),
            ("name", json!("/private/demo.txt")),
            ("mediaType", json!("image/png")),
            ("path", json!("/private/demo.txt")),
        ] {
            bad["attachment"][field] = replacement;
            a.put(KIND, id, &bad).unwrap();
            let page = replica::export_allowed(&a, 0, &allowed).unwrap();
            assert!(replica::apply(&b, page, &allowed).is_err());
            assert_eq!(b.revision().unwrap(), 0);
            bad = serde_json::to_value(&original).unwrap();
        }
        bad["dataBase64"] = json!(STANDARD.encode("fake"));
        a.put(KIND, id, &bad).unwrap();
        assert!(
            replica::apply(
                &b,
                replica::export_allowed(&a, 0, &allowed).unwrap(),
                &allowed
            )
            .is_err()
        );
        assert_eq!(b.revision().unwrap(), 0);
        let malformed = file(&a, &p, b"\xff");
        let raw = serde_json::to_string(&malformed).unwrap();
        assert!(validate_record(&malformed.attachment.attachment_id, &a.id(), &raw).is_err());
        a.put(KIND, id, &original).unwrap();
        let page = replica::export_allowed(&a, 0, &allowed).unwrap();
        assert_eq!(replica::apply(&b, page.clone(), &allowed).unwrap(), 2);
        assert_eq!(replica::apply(&b, page, &allowed).unwrap(), 0);
    }

    #[test]
    fn history_requires_matching_project_metadata_and_arrival_of_the_signed_file() {
        let root = tempfile::tempdir().unwrap();
        let db = Db::open(&root.path().join("state"), "attachment fixture").unwrap();
        let p = uid();
        let data = file(&db, &p, b"hello");
        let t: Thread = serde_json::from_value(json!({"threadId":"t","turnId":"u","projectId":p,
            "ownerId":db.id(),"title":"Test","agent":"fake","location":{"kind":"local"},
            "status":"completed","updatedAt":1,"access":"read"}))
        .unwrap();
        let mut item = Item {
            thread_id: t.thread_id.clone(),
            owner_id: db.id(),
            turn_id: t.turn_id.clone(),
            item_id: uid(),
            role: "user".into(),
            position: 1,
            text: "review".into(),
            attachments: vec![data.attachment.clone()],
        };
        validate_item(&item).unwrap();
        let visible = |item: &Item| {
            let mut items = [item.clone()];
            resolve_history(&db, &t, &mut items).unwrap();
            !items[0].attachments.is_empty()
        };
        assert!(!visible(&item));
        db.put(KIND, &data.attachment.attachment_id, &data).unwrap();
        assert!(visible(&item));
        item.role = "tool".into();
        assert!(validate_item(&item).is_err());
        item.role = "user".into();
        item.attachments.push(data.attachment.clone());
        assert!(validate_item(&item).is_err());
        item.attachments.truncate(1);
        item.attachments[0].name = "forged.txt".into();
        assert!(!visible(&item));
        let different = file(&db, &uid(), b"private");
        db.put(KIND, &different.attachment.attachment_id, &different)
            .unwrap();
        item.attachments[0] = different.attachment;
        assert!(!visible(&item));
    }
}
