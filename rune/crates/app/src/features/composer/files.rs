//! Attached files. Everything the server documents about them is checked
//! here first, so a person hears about a problem before anything is sent.

use lil_rune_core::{
    Failure,
    protocol::{AttachmentMediaType, UploadAttachment},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::{
    io::Read,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub const MAX_FILES: usize = 4;
const MAX_TOTAL: usize = 768 << 10;
const MAX_TEXT: usize = 64 << 10;
/// The server also bounds text across one message.
const MAX_TEXT_TOTAL: usize = 128 << 10;
const MAX_IMAGE: usize = 512 << 10;
const MAX_SIDE: u32 = 2048;
const MAX_NAME: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Media {
    Text,
    Png,
    Jpeg,
}

impl Media {
    pub fn image(self) -> bool {
        self != Self::Text
    }

    fn wire(self) -> AttachmentMediaType {
        match self {
            Self::Text => AttachmentMediaType::Text,
            Self::Png => AttachmentMediaType::Png,
            Self::Jpeg => AttachmentMediaType::Jpeg,
        }
    }
}

/// An upload the server confirmed. It belongs to one project for good.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Uploaded {
    pub project: String,
    pub id: String,
}

/// Where a file's upload stands. Not saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Progress {
    #[default]
    Idle,
    Uploading,
    Failed(Failure),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    /// Identifies this file in the window only.
    #[serde(skip, default = "next_id")]
    pub id: u64,
    pub name: String,
    pub media: Media,
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub data: Arc<Vec<u8>>,
    /// Kept so that sending again never uploads again.
    #[serde(default)]
    pub uploaded: Option<Uploaded>,
    /// The last upload whose reply was lost. The server gives identical
    /// content the same ID, so a fresh upload settles it.
    #[serde(default)]
    pub unconfirmed: Option<String>,
    #[serde(skip)]
    pub progress: Progress,
}

impl File {
    /// Check one file by its content. Its extension proves nothing.
    pub fn new(name: &str, data: Vec<u8>) -> Result<Self, String> {
        let name = clean(name);
        if data.is_empty() {
            return Err(format!("“{name}” is empty."));
        }
        let media = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            Media::Png
        } else if data.starts_with(&[0xff, 0xd8, 0xff]) {
            Media::Jpeg
        } else {
            Media::Text
        };
        match media {
            Media::Text => {
                let readable = std::str::from_utf8(&data).is_ok_and(|words| {
                    !words
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                });
                if !readable {
                    return Err(format!(
                        "“{name}” isn’t plain text, PNG or JPEG. Attach one of those."
                    ));
                }
                if data.len() > MAX_TEXT {
                    return Err(too_large(&name, data.len(), "Text files", MAX_TEXT));
                }
            }
            Media::Png | Media::Jpeg => {
                if data.len() > MAX_IMAGE {
                    return Err(too_large(&name, data.len(), "Images", MAX_IMAGE));
                }
                let size = match media {
                    Media::Png => png_size(&data),
                    _ => jpeg_size(&data),
                };
                let Some((width, height)) = size else {
                    return Err(format!("“{name}” is damaged or animated. Export it again."));
                };
                if width > MAX_SIDE || height > MAX_SIDE {
                    return Err(format!(
                        "“{name}” is {width} × {height}. Images can be up to {MAX_SIDE} pixels on each side. Make it smaller and attach it again."
                    ));
                }
            }
        }
        Ok(Self {
            id: next_id(),
            name,
            media,
            data: Arc::new(data),
            uploaded: None,
            unconfirmed: None,
            progress: Progress::Idle,
        })
    }

    /// Read a file someone picked or dropped. Blocks, so never call it from
    /// the window's thread.
    pub fn read(path: &Path) -> Result<Self, String> {
        let name = path
            .file_name()
            .map_or_else(|| "file".into(), |name| name.to_string_lossy().into_owned());
        let shown = clean(&name);
        let failed = |_| format!("“{shown}” can’t be read. Check that you can open it.");
        let info = std::fs::metadata(path).map_err(failed)?;
        if info.is_dir() {
            return Err(format!(
                "“{shown}” is a folder. Attach the files inside it."
            ));
        }
        if !info.is_file() {
            // Opening a pipe could wait forever.
            return Err(format!("“{shown}” isn’t a regular file."));
        }
        let size = info.len();
        let file = std::fs::File::open(path).map_err(failed)?;
        let mut data = vec![];
        // One byte past the limit is enough to say no to a huge file.
        file.take(MAX_IMAGE as u64 + 1)
            .read_to_end(&mut data)
            .map_err(failed)?;
        if data.len() > MAX_IMAGE {
            return Err(format!(
                "“{shown}” is {}. Images can be up to 512 KB and text files up to 64 KB.",
                kilobytes(size as usize)
            ));
        }
        Self::new(&name, data)
    }

    pub fn uploaded_to(&self, project: &str) -> Option<&str> {
        let done = self.uploaded.as_ref()?;
        (done.project == project).then_some(done.id.as_str())
    }

    pub fn upload(&self, request_id: String, project: &str) -> UploadAttachment {
        UploadAttachment {
            request_id,
            project_id: project.to_owned(),
            name: self.name.clone(),
            media_type: self.media.wire(),
            data_base64: encode(&self.data),
        }
    }

    pub fn size(&self) -> String {
        kilobytes(self.data.len())
    }
}

/// Add a checked file, or say why it doesn't fit with the others.
pub fn add(files: &mut Vec<File>, file: File) -> Result<(), String> {
    let name = &file.name;
    if files
        .iter()
        .any(|other| other.name == *name && other.data == file.data)
    {
        return Err(format!("“{name}” is already attached."));
    }
    if files.len() >= MAX_FILES {
        return Err(format!(
            "A message can carry {MAX_FILES} files. “{name}” wasn’t added."
        ));
    }
    let total = |wanted: fn(Media) -> bool| -> usize {
        files
            .iter()
            .chain([&file])
            .filter(|file| wanted(file.media))
            .map(|file| file.data.len())
            .sum()
    };
    if total(|_| true) > MAX_TOTAL {
        return Err(format!(
            "Files in one message can total 768 KB. “{name}” wasn’t added."
        ));
    }
    if total(|media| !media.image()) > MAX_TEXT_TOTAL {
        return Err(format!(
            "Text files in one message can total 128 KB. “{name}” wasn’t added."
        ));
    }
    files.push(file);
    Ok(())
}

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn too_large(name: &str, size: usize, kind: &str, limit: usize) -> String {
    format!(
        "“{name}” is {}. {kind} can be up to {}.",
        kilobytes(size),
        kilobytes(limit)
    )
}

fn kilobytes(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..0x10_0000 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// The server takes a display name, never a path or invisible characters.
fn clean(name: &str) -> String {
    let mut name: String = name
        .chars()
        .map(|c| if refused(c) { '-' } else { c })
        .collect();
    name = name.trim().to_owned();
    if name.len() > MAX_NAME {
        // Shorten the middle so that the extension survives.
        let tail = name
            .rfind('.')
            .map(|at| name[at..].to_owned())
            .filter(|tail| tail.len() <= 16)
            .unwrap_or_default();
        let mut end = MAX_NAME - tail.len();
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name = format!("{}{tail}", name[..end].trim_end());
    }
    if matches!(name.as_str(), "" | "." | "..") {
        name = "file".into();
    }
    name
}

fn refused(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '/' | '\\'
                | ':'
                | '\u{ad}'
                | '\u{61c}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
        )
}

/// Width and height, or `None` for a damaged or animated image.
fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize| {
        let bytes: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    };
    if data.get(12..16)? != b"IHDR" {
        return None;
    }
    let size = (number(16)?, number(20)?);
    let mut at = 8;
    loop {
        match data.get(at + 4..at + 8)? {
            b"acTL" => return None,
            b"IDAT" => break,
            _ => at = at.checked_add(12)?.checked_add(number(at)? as usize)?,
        }
    }
    (size.0 > 0 && size.1 > 0).then_some(size)
}

fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    let short = |at: usize| Some(u32::from(*data.get(at)?) << 8 | u32::from(*data.get(at + 1)?));
    let mut at = 2;
    loop {
        if *data.get(at)? != 0xff {
            return None;
        }
        match *data.get(at + 1)? {
            // Fill bytes and markers without a length.
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            0xd9 | 0xda => return None,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                let size = (short(at + 7)?, short(at + 5)?);
                return (size.0 > 0 && size.1 > 0).then_some(size);
            }
            _ => at += 2 + short(at + 2)? as usize,
        }
    }
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn encode(data: &[u8]) -> String {
    let mut text = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let byte = |at: usize| u32::from(part.get(at).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for at in 0..4 {
            text.push(if at > part.len() {
                '='
            } else {
                char::from(ALPHABET[(bits >> (18 - 6 * at)) as usize & 63])
            });
        }
    }
    text
}

fn decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=').as_bytes();
    let mut data = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for part in text.chunks(4) {
        let mut bits = 0;
        for at in 0..4 {
            let value = match part.get(at) {
                Some(c) => ALPHABET.iter().position(|known| known == c)?,
                None => 0,
            };
            bits = bits << 6 | value as u32;
        }
        let bytes = bits.to_be_bytes();
        data.extend_from_slice(&bytes[1..part.len().max(1)]);
    }
    Some(data)
}

fn to_base64<S: Serializer>(data: &Arc<Vec<u8>>, output: S) -> Result<S::Ok, S::Error> {
    output.serialize_str(&encode(data))
}

fn from_base64<'de, D: Deserializer<'de>>(input: D) -> Result<Arc<Vec<u8>>, D::Error> {
    decode(&String::deserialize(input)?)
        .map(Arc::new)
        .ok_or_else(|| D::Error::custom("This file is damaged"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enough of an image for its header to be read.
    fn png(width: u32, height: u32) -> Vec<u8> {
        rune::encode_png_rgba8(width, height, &vec![9; (width * height * 4) as usize]).unwrap()
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut data = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xc0, 0, 11, 8];
        data.extend(height.to_be_bytes());
        data.extend(width.to_be_bytes());
        data.extend([1, 1, 0x11, 0]);
        data
    }

    #[test]
    fn base64_matches_the_standard_and_reverses() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(encode(plain.as_bytes()), coded);
            assert_eq!(decode(coded).unwrap(), plain.as_bytes());
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(decode(&encode(&all)).unwrap(), all);
        assert!(decode("%%%%").is_none());
    }

    #[test]
    fn content_decides_the_type_and_limits_apply_first() {
        assert_eq!(
            File::new("a.png", b"words".into()).ok().unwrap().media,
            Media::Text
        );
        assert_eq!(
            File::new("a.txt", png(3, 2)).ok().unwrap().media,
            Media::Png
        );
        assert_eq!(File::new("a", jpeg(8, 9)).ok().unwrap().media, Media::Jpeg);
        for (name, data, words) in [
            ("a.txt", vec![], "is empty"),
            ("a.pdf", b"%PDF\x00\x01".to_vec(), "isn’t plain text"),
            ("a.txt", vec![0xff, 0xfe, 0x41], "isn’t plain text"),
            (
                "a.txt",
                vec![b'a'; (64 << 10) + 1],
                "is 65 KB. Text files can be up to 64 KB",
            ),
            ("a.jpg", jpeg(2049, 5), "is 2049 × 5"),
            ("a.jpg", vec![0xff, 0xd8, 0xff, 0xd9], "damaged"),
            ("a.png", b"\x89PNG\r\n\x1a\n".to_vec(), "damaged"),
        ] {
            let error = File::new(name, data).err().unwrap();
            assert!(error.contains(words), "{error}");
        }
        let mut huge = png(1, 1);
        huge.resize((512 << 10) + 1, 0);
        assert!(
            File::new("a.png", huge)
                .err()
                .unwrap()
                .contains("Images can be up to 512 KB")
        );
    }

    #[test]
    fn a_message_has_its_own_limits() {
        let text =
            |name: &str, fill: u8, size: usize| File::new(name, vec![fill; size]).ok().unwrap();
        let mut files = vec![];
        add(&mut files, text("a", b'a', 60 << 10)).unwrap();
        assert!(
            add(&mut files, text("a", b'a', 60 << 10))
                .unwrap_err()
                .contains("already")
        );
        add(&mut files, text("a", b'b', 60 << 10)).unwrap();
        assert!(
            add(&mut files, text("c", b'c', 60 << 10))
                .unwrap_err()
                .contains("128 KB")
        );
        add(&mut files, text("d", b'd', 1)).unwrap();
        add(&mut files, text("e", b'e', 1)).unwrap();
        assert!(
            add(&mut files, text("f", b'f', 1))
                .unwrap_err()
                .contains("4 files")
        );

        let image = |fill: u8| {
            let mut data = jpeg(9, 9);
            data.resize(400 << 10, fill);
            File::new("i.jpg", data).ok().unwrap()
        };
        let mut files = vec![];
        add(&mut files, image(1)).unwrap();
        assert!(add(&mut files, image(2)).unwrap_err().contains("768 KB"));
    }

    #[test]
    fn names_become_ones_the_server_accepts() {
        assert_eq!(clean("a/b\\c:d\u{202e}.txt"), "a-b-c-d-.txt");
        assert_eq!(clean(" .. "), "file");
        let long = clean(&format!("{}.jpeg", "é".repeat(100)));
        assert!(long.len() <= MAX_NAME && long.ends_with(".jpeg"));
    }
}
