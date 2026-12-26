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
    commit::Pending,
    db::Db,
    error::{Error, Result},
};
use miso_protocol::{
    Attachment, AttachmentMediaType as Media, AttachmentRef, Item, ReadAttachment, Thread,
    UploadAttachment,
};
use miso_store::kinds;
use zeroize::Zeroizing;

fn invalid() -> Error {
    Error::invalid("Invalid or oversized attachment")
}

impl super::Scope<'_> {
    pub(crate) fn upload_attachment(
        &self,
        input: UploadAttachment,
    ) -> Result<Pending<AttachmentRef>> {
        if !self.grant.permits(&input.project_id) {
            return Err(Error::forbidden());
        }
        self.db.read(kinds::PROJECT, &input.project_id)?;
        if !validation::valid_name(&input.name) {
            return Err(invalid());
        }
        let bytes = checked_bytes(self.db, &input.name, input.media_type, &input.data_base64)?;
        let file = validation::from_upload(self.db.id(), input, &bytes)?;
        let meta = &file.attachment;
        let id = &meta.attachment_id;
        let created = !self.db.has_attachment(id)?;
        if created {
            self.db.write(kinds::ATTACHMENT, id, &file)?;
        }
        // An upload can precede its first history reference. Remember the
        // uploader even on deduplication, without granting a new read scope.
        if !self.grant.allows("read") || self.grant.account_id.is_some() {
            self.db.write_local(
                kinds::UPLOAD,
                &format!("{}:{id}", self.grant.client_id),
                &true,
            )?;
        }
        if created {
            let change = Change::Project(meta.project_id.clone());
            Ok(Pending::new(file.attachment).notify(change))
        } else {
            Ok(Pending::new(file.attachment))
        }
    }

    pub(crate) fn read_attachment(&self, input: ReadAttachment) -> Result<Attachment> {
        let (file, _) = self.attachment(&input.attachment_id, None)?;
        Ok(file)
    }

    pub(super) fn inputs(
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
            let project = thread.project_id.as_deref().ok_or_else(invalid)?;
            let (file, bytes) = self.attachment(&id, Some(project))?;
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
        let uploaded_here = || {
            self.db
                .read_local(kinds::UPLOAD, &format!("{}:{id}", self.grant.client_id))
        };
        // A full member can use replicated input on a paired turn. A run-only
        // client can only supply attachments it uploaded on this device.
        let reader = self.grant.allows("read");
        if !reader
            && (turn_project.is_none()
                || (!self.grant.allows("pairedRun") && uploaded_here()? != Some(true)))
        {
            return Err(Error::forbidden());
        }
        let file: Attachment = self.db.read(kinds::ATTACHMENT, id)?;
        let meta = &file.attachment;
        if !self.grant.permits(&meta.project_id)
            || turn_project.is_some_and(|project| project != meta.project_id)
        {
            return Err(Error::forbidden());
        }
        // Project membership alone cannot expose another account's uploads,
        // including by passing a known attachment ID to a different agent.
        if reader
            && let Some(account) = &self.grant.account_id
            && uploaded_here()? != Some(true)
            && !self.db.account_references_attachment(account, meta)?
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
    if db.contains_credential(name, Some(&bytes))? {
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
            if Some(&meta.project_id) == thread.project_id.as_ref()
                && db.matches_attachment(&meta)?
            {
                found.push(meta);
            }
        }
        item.attachments = found;
    }
    Ok(())
}
