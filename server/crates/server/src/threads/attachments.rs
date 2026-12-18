//! Immutable, project-bound inputs. Bytes stay in SQLCipher and on signed
//! replica pages. Never accept client paths, file URLs or network URLs.

mod inputs;
mod media;
#[cfg(test)]
mod tests;
mod validation;

pub(crate) use inputs::Inputs;
pub(crate) use validation::{validate_item, validate_record};

use crate::{
    Change,
    api::Call,
    db::Db,
    error::{Error, Result},
};
use lil_code_protocol::{
    Attachment, AttachmentMediaType as Media, AttachmentRef, Item, Project, ReadAttachment, Thread,
    UploadAttachment,
};
use rusqlite::{OptionalExtension, params};
use zeroize::Zeroizing;

const KIND: &str = "attachment";

fn invalid() -> Error {
    Error::invalid("Invalid or oversized attachment")
}

impl Call<'_> {
    pub(crate) fn upload_attachment(&mut self, input: UploadAttachment) -> Result<AttachmentRef> {
        if !self.grant.permits(&input.project_id) {
            return Err(Error::forbidden());
        }
        self.db.get::<Project>("project", &input.project_id)?;
        if !validation::valid_name(&input.name) {
            return Err(invalid());
        }
        let bytes = checked_bytes(self.db, &input.name, input.media_type, &input.data_base64)?;
        let file = validation::from_upload(self.db.id(), input, &bytes)?;
        let meta = &file.attachment;
        let id = &meta.attachment_id;
        let exists: bool = self.db.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE kind='attachment' AND id=?)",
            [id],
            |row| row.get(0),
        )?;
        if !exists {
            self.db.put(KIND, id, &file)?;
            self.changed = Some(Change::Project(meta.project_id.clone()));
        }
        // Even a deduplicated upload lets a run-only client use this input.
        // This capability is device-local and grants no direct read access.
        if !self.grant.allows("read") {
            self.db
                .remember("upload", &format!("{}:{id}", self.grant.client_id), &true)?;
        }
        Ok(file.attachment)
    }

    pub(crate) fn read_attachment(&self, input: ReadAttachment) -> Result<Attachment> {
        let (file, _) = self.attachment(&input.attachment_id, None)?;
        Ok(file)
    }

    pub(crate) fn inputs(
        &self,
        thread: &Thread,
        ids: Vec<String>,
        prompt: String,
    ) -> Result<Inputs> {
        if ids.len() > validation::MAX_FILES {
            return Err(invalid());
        }
        let mut inputs = Inputs {
            prompt,
            ..Inputs::default()
        };
        for id in ids {
            let (file, bytes) = self.attachment(&id, Some(&thread.project_id))?;
            inputs.push(&thread.agent, file, &bytes)?;
        }
        validation::check_refs(&inputs.refs)?;
        Ok(inputs)
    }

    fn attachment(
        &self,
        id: &str,
        turn_project: Option<&str>,
    ) -> Result<(Attachment, Zeroizing<Vec<u8>>)> {
        if !validation::valid_hash(id) {
            return Err(invalid());
        }
        // A full member can use replicated input on a paired turn. A run-only
        // client can only supply attachments it uploaded on this device.
        if !self.grant.allows("read") {
            if turn_project.is_none() {
                return Err(Error::forbidden());
            }
            if !self.grant.allows("pairedRun")
                && self
                    .db
                    .local::<bool>("upload", &format!("{}:{id}", self.grant.client_id))?
                    != Some(true)
            {
                return Err(Error::forbidden());
            }
        }
        let file: Attachment = self.db.get(KIND, id)?;
        let meta = &file.attachment;
        if !self.grant.permits(&meta.project_id)
            || turn_project.is_some_and(|project| project != meta.project_id)
        {
            return Err(Error::forbidden());
        }
        let bytes = checked_bytes(self.db, &meta.name, meta.media_type, &file.data_base64)?;
        Ok((file, bytes))
    }
}

// Compare inside SQLCipher on upload and every subsequent use. A credential
// added or rotated after upload may now occur in the name or payload.
fn checked_bytes(
    db: &Db,
    name: &str,
    media_type: Media,
    encoded: &str,
) -> Result<Zeroizing<Vec<u8>>> {
    let bytes = media::decode(media_type, encoded)?;
    let matches: bool = db.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM records WHERE kind='account' AND id LIKE 'credential:%'
         AND body!='null' AND (instr(?1,json_extract(body,'$.credential'))>0
         OR instr(?2,CAST(json_extract(body,'$.credential') AS BLOB))>0))",
        params![name, bytes.as_slice()],
        |row| row.get(0),
    )?;
    if matches {
        return Err(invalid());
    }
    Ok(bytes)
}

// Attachment and item rows may arrive on separate pages. Only display
// references whose metadata exactly matches the signed attachment record.
pub(crate) fn resolve_history(db: &Db, thread: &Thread, items: &mut [Item]) -> Result<()> {
    for item in items.iter_mut().filter(|item| !item.attachments.is_empty()) {
        let mut found = Vec::with_capacity(item.attachments.len());
        for meta in std::mem::take(&mut item.attachments) {
            if meta.project_id == thread.project_id && matches_record(db, &meta)? {
                found.push(meta);
            }
        }
        item.attachments = found;
    }
    Ok(())
}

fn matches_record(db: &Db, meta: &AttachmentRef) -> Result<bool> {
    let raw: Option<String> = db
        .conn
        .query_row(
            "SELECT json_extract(body,'$.attachment') FROM records
             WHERE kind='attachment' AND id=? AND writer=?",
            [&meta.attachment_id, &meta.owner_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else { return Ok(false) };
    Ok(serde_json::from_str::<AttachmentRef>(&raw)? == *meta)
}
