//! Keep model input separate from the item saved to history. Only metadata
//! goes in the transcript. Expanded text and data URLs go to the worker.

use super::invalid;
use crate::error::{Error, Result};
use lil_code_protocol::{Attachment, AttachmentMediaType as Media, AttachmentRef};

#[derive(Default)]
pub(crate) struct Inputs {
    pub refs: Vec<AttachmentRef>,
    pub prompt: String,
    pub image_urls: Vec<String>,
}

impl Inputs {
    pub(super) fn push(&mut self, agent: &str, file: Attachment, bytes: &[u8]) -> Result<()> {
        let meta = file.attachment;
        match meta.media_type {
            Media::Text => {
                let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
                self.prompt.push_str("\n\n[Text attachment: ");
                self.prompt.push_str(&meta.name);
                self.prompt.push_str("]\n");
                self.prompt.push_str(text);
            }
            Media::Png | Media::Jpeg => {
                if agent != "codex" {
                    return Err(Error::invalid("Image input requires Codex"));
                }
                let mime = if meta.media_type == Media::Png {
                    "image/png"
                } else {
                    "image/jpeg"
                };
                self.image_urls
                    .push(format!("data:{mime};base64,{}", file.data_base64));
            }
        }
        self.refs.push(meta);
        Ok(())
    }
}
