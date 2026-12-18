//! Bound the encoded and decoded payload before invoking a media decoder.
//! Only new uploads and incoming replica records need a full decode of the image.

use super::invalid;
use crate::error::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use lil_code_protocol::AttachmentMediaType as Media;
use std::io::Cursor;
use zeroize::Zeroizing;
use zune_jpeg::{JpegDecoder, zune_core::options::DecoderOptions};

const MAX_TEXT: usize = 64 * 1024;
const MAX_IMAGE: usize = 512 * 1024;
const MAX_SIDE: u32 = 2048;

pub(super) fn limit(media: Media) -> usize {
    match media {
        Media::Text => MAX_TEXT,
        Media::Png | Media::Jpeg => MAX_IMAGE,
    }
}

pub(super) fn decode(media: Media, encoded: &str) -> Result<Zeroizing<Vec<u8>>> {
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

pub(super) fn validate(media: Media, bytes: &[u8]) -> Result<()> {
    match media {
        Media::Text => validate_text(bytes),
        Media::Png => validate_png(bytes),
        Media::Jpeg => validate_jpeg(bytes),
    }
}

fn validate_text(bytes: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(invalid());
    }
    Ok(())
}

fn validate_png(bytes: &[u8]) -> Result<()> {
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
    Ok(())
}

fn validate_jpeg(bytes: &[u8]) -> Result<()> {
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
    Ok(())
}
