//! Files sent with a prompt. Each loads when it comes on screen or is opened.

use super::{message, turns};
use crate::{App, ui};
use lil_rune_core::{
    Failure,
    model::{Item, Kept},
    protocol::{AttachmentMediaType, AttachmentRef, ReadAttachment, methods::ATTACHMENT_READ},
};
use rune::{El, ImageLimits, Pixels, Tx, col, icon, row, text};
use rune_kit::{ButtonVariant, Kit, Spinner, glyphs};
use serde::Deserialize;

/// Largest side kept in memory, in pixels.
const PIXELS: u32 = 1024;
/// Largest preview on screen, in points.
const PREVIEW: (f32, f32) = (360.0, 280.0);

pub enum File {
    Loading,
    Image {
        pixels: Pixels,
        size: (u32, u32),
    },
    Text(String),
    /// The server refused or couldn't be reached.
    Failed(Failure),
    /// It arrived, but it isn't what it claims to be.
    Broken,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Contents {
    data_base64: String,
}

enum Decoded {
    Image(u32, u32, Vec<u8>),
    Text(String),
    Broken,
}

fn read(app: &mut App, file: &AttachmentRef) {
    let state = &mut app.features.transcript;
    let id = file.attachment_id.clone();
    if matches!(
        state.files.get(&id),
        Some(File::Loading | File::Image { .. } | File::Text(_))
    ) {
        return;
    }
    state.files.insert(id.clone(), File::Loading);
    let visit = state.visit;
    let file = file.clone();
    let project = file.project_id.clone();
    app.load(
        ATTACHMENT_READ,
        ReadAttachment { attachment_id: id },
        Some(&project),
        move |app, reply: Result<Contents, _>| {
            if app.features.transcript.visit != visit {
                return;
            }
            match reply {
                // Decoding is slow enough to drop frames.
                Ok(reply) => {
                    let work = decode(file.media_type, file.byte_length, reply.data_base64);
                    app.link.run(work, move |app: &mut App, decoded| {
                        let state = &mut app.features.transcript;
                        if state.visit == visit {
                            state.files.insert(file.attachment_id, shown(decoded));
                        }
                    });
                }
                Err(failure) => {
                    let files = &mut app.features.transcript.files;
                    files.insert(file.attachment_id, File::Failed(failure));
                }
            }
        },
    );
}

fn shown(decoded: Decoded) -> File {
    match decoded {
        Decoded::Image(w, h, rgba) => File::Image {
            pixels: Pixels::from_rgba(w, h, rgba),
            size: (w, h),
        },
        Decoded::Text(words) => File::Text(words),
        Decoded::Broken => File::Broken,
    }
}

async fn decode(kind: AttachmentMediaType, length: usize, data: String) -> Decoded {
    let Some(bytes) = base64(&data).filter(|bytes| bytes.len() == length) else {
        return Decoded::Broken;
    };
    match kind {
        AttachmentMediaType::Text => {
            String::from_utf8(bytes).map_or(Decoded::Broken, Decoded::Text)
        }
        AttachmentMediaType::Png | AttachmentMediaType::Jpeg => {
            match rune::decode_rgba_scaled(bytes, PIXELS, ImageLimits::new()).await {
                Ok((w, h, rgba)) if w > 0 && h > 0 => Decoded::Image(w, h, rgba),
                _ => Decoded::Broken,
            }
        }
    }
}

/// Standard padded base64. Anything else is `None`.
pub fn base64(data: &str) -> Option<Vec<u8>> {
    let data = data.as_bytes();
    if !data.len().is_multiple_of(4) {
        return None;
    }
    let body = data.strip_suffix(b"==").or_else(|| data.strip_suffix(b"="));
    let body = body.unwrap_or(data);
    let mut out = Vec::with_capacity(body.len() / 4 * 3 + 2);
    for group in body.chunks(4) {
        let mut bits = 0u32;
        for c in group {
            let value = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            bits = bits << 6 | u32::from(value);
        }
        let bytes = (bits << (6 * (4 - group.len()))).to_be_bytes();
        out.extend(bytes[1..].iter().take(group.len() - 1));
    }
    Some(out)
}

pub fn list(app: &App, item: &Item, k: &Kit) -> Vec<El> {
    item.attachments
        .iter()
        .enumerate()
        .map(|(i, file)| match file {
            Kept::Known(file) => attachment(app, item, i, file, k),
            Kept::Unknown(_) => ui::note(k, "An attachment this version can’t show."),
        })
        .collect()
}

fn attachment(app: &App, item: &Item, i: usize, file: &AttachmentRef, k: &Kit) -> El {
    let state = &app.features.transcript;
    let key = format!("file-{}-{i}", item.item_id);
    if !app.allows(ATTACHMENT_READ, Some(&file.project_id)) {
        return col()
            .gap(4.0)
            .child(name(k, file))
            .child(ui::note(k, "This connection can’t open attachments."));
    }
    let loaded = state.files.get(&file.attachment_id);
    let content = match loaded {
        Some(File::Failed(failure)) => col()
            .w_full()
            .gap(6.0)
            .child(name(k, file))
            .child(if failure.is("not_found") {
                ui::note(k, "This file isn’t on this device yet.")
            } else {
                ui::failure(k, failure)
            })
            .child(again(k, &key, file)),
        Some(File::Broken) => col()
            .w_full()
            .gap(6.0)
            .child(name(k, file))
            .child(ui::note(k, "This file can’t be shown. It may be damaged."))
            .child(again(k, &key, file)),
        _ if file.media_type == AttachmentMediaType::Text => document(app, &key, file, loaded, k),
        Some(File::Image { pixels, size }) => {
            let (w, h) = fit(*size);
            col()
                .w(w)
                .max_w_full()
                .h(h)
                .radius(k.radius.md)
                .role("img")
                .label(file.name.clone())
                .pixels(pixels)
        }
        _ => {
            let file = file.clone();
            col()
                .w(200.0)
                .h(120.0)
                .center()
                .gap(8.0)
                .radius(k.radius.md)
                .fill(k.c.layer_03)
                .role("status")
                .label(format!("Loading {}", file.name))
                .child(Spinner::new().build(k))
                .on_visible(move |app: &mut App, visible, _: &mut Tx| {
                    if visible {
                        read(app, &file);
                    }
                })
        }
    };
    content.key(key)
}

fn fit((w, h): (u32, u32)) -> (f32, f32) {
    let (w, h) = (w as f32, h as f32);
    let scale = (PREVIEW.0 / w).min(PREVIEW.1 / h).min(1.0);
    ((w * scale).max(24.0), (h * scale).max(24.0))
}

fn document(app: &App, key: &str, file: &AttachmentRef, loaded: Option<&File>, k: &Kit) -> El {
    let opened = format!("{key}-open");
    let open = app.features.transcript.open.contains(&opened);
    let mut card = col().w_full().gap(8.0).child(name(k, file));
    if open {
        card = match loaded {
            Some(File::Text(words)) if words.is_empty() => {
                card.child(ui::note(k, "This file is empty."))
            }
            Some(File::Text(words)) => card.child(message::block(
                k,
                &format!("{key}-text"),
                "Attached text",
                words,
            )),
            _ => card.child(ui::loading(k, "Opening file")),
        };
    }
    let label = if open { "Hide file" } else { "Show file" };
    let file = file.clone();
    card.child(turns::quiet(
        k,
        &format!("{key}-toggle"),
        label,
        true,
        move |app, _| {
            app.features.transcript.toggle(&opened);
            read(app, &file);
        },
    ))
}

fn again(k: &Kit, key: &str, file: &AttachmentRef) -> El {
    let file = file.clone();
    let from = format!("{key}-again");
    let to = match file.media_type {
        AttachmentMediaType::Text => format!("{key}-toggle"),
        _ => "composer-text".into(),
    };
    row().child(ui::button(
        k,
        &from.clone(),
        "Try again",
        ButtonVariant::Neutral,
        true,
        move |app, _| {
            app.pass(&from, &to);
            read(app, &file);
        },
    ))
}

fn name(k: &Kit, file: &AttachmentRef) -> El {
    let mark = match file.media_type {
        AttachmentMediaType::Text => &glyphs::FILE_TEXT,
        AttachmentMediaType::Png | AttachmentMediaType::Jpeg => &glyphs::FILE_IMAGE,
    };
    row()
        .gap(8.0)
        .items_center()
        .child(icon(mark, 14.0).color(k.c.icon_muted))
        .child(
            text(file.name.clone())
                .font(k.ty.ui)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate_middle(),
        )
        .child(
            text(size(file.byte_length))
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
}

fn size(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        _ => format!("{} KB", bytes.div_ceil(1024)),
    }
}
