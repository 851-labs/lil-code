//! Decode complete groups of resumable changes.

use super::{Client, Error, Result, body};
use bytes::Bytes;
use miso_protocol::{Change, ChangeEvent, MAX_CHANGE_BYTES, MAX_CHANGES, Reset};
use reqwest::{Method, Response, header::CONTENT_TYPE};

const MAX_TEXT_FRAME: usize = 16 * 1024;

/// A stream of raw SSE bytes, including comments and keepalives.
pub struct EventBytes(Response);

impl EventBytes {
    /// Read the next transport chunk. An event may cross chunk boundaries.
    pub async fn next_chunk(&mut self) -> Result<Option<Bytes>> {
        Ok(self.0.chunk().await?)
    }
}

/// An incremental decoder for the server's UTF-8 event stream.
struct Frames {
    stream: EventBytes,
    chunk: Bytes,
    pending: Vec<u8>,
}

impl Client {
    /// Relay raw server-sent changes after a snapshot or complete group.
    pub async fn change_bytes(&self, after: &str) -> Result<EventBytes> {
        let response = self
            .endpoint(Method::GET, "events")
            .query(&[("after", after)])
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            let bytes = body(response, 8192).await?;
            return Err(self.rejection(status.as_u16(), &bytes));
        }
        let mime = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next());
        if mime != Some("text/event-stream") {
            return Err(Error::InvalidResponse(status.as_u16()));
        }
        Ok(EventBytes(response))
    }

    /// Follow a workspace or conversation snapshot. The caller owns the
    /// last applied cursor and decides when to reconnect.
    pub async fn events_after(&self, after: &str) -> Result<Changes> {
        Ok(Changes {
            stream: Frames::new(self.change_bytes(after).await?),
            group: Group::default(),
        })
    }
}

impl Frames {
    fn new(stream: EventBytes) -> Self {
        Self {
            stream,
            chunk: Bytes::new(),
            pending: Vec::new(),
        }
    }

    async fn frame(&mut self) -> Result<Option<Fields>> {
        const LIMIT: usize = MAX_CHANGE_BYTES + 1024;
        loop {
            if self.chunk.is_empty() {
                let Some(next) = self.stream.next_chunk().await? else {
                    self.pending.clear();
                    return Ok(None);
                };
                self.chunk = next;
            }
            let len = self
                .chunk
                .iter()
                .position(|b| *b == b'\n')
                .map_or(self.chunk.len(), |i| i + 1);
            if len > LIMIT - self.pending.len() {
                return Err(Error::ResponseTooLarge(LIMIT));
            }
            self.pending.extend_from_slice(&self.chunk.split_to(len));
            if self.pending.ends_with(b"\n\n") || self.pending.ends_with(b"\n\r\n") {
                let size = self.pending.len();
                let fields = fields(&self.pending);
                self.pending.clear();
                let fields = fields?;
                if fields.kind == "text" && size > MAX_TEXT_FRAME {
                    return Err(Error::ResponseTooLarge(MAX_TEXT_FRAME));
                }
                if !fields.kind.is_empty() {
                    return Ok(Some(fields));
                }
            } else if matches!(self.pending.as_slice(), b"\n" | b"\r\n") {
                self.pending.clear();
            }
        }
    }
}

struct Fields {
    kind: String,
    data: String,
    id: Option<String>,
}

fn fields(frame: &[u8]) -> Result<Fields> {
    let mut id = None;
    let frame = std::str::from_utf8(frame).map_err(|_| Error::InvalidEvent)?;
    let mut kind = "";
    let mut data = String::new();
    for line in frame.lines() {
        let Some((field, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => kind = value,
            "id" => id = Some(value.into()),
            "data" => {
                data.push_str(value);
                data.push('\n');
            }
            _ => {}
        }
    }
    Ok(Fields {
        kind: kind.into(),
        data,
        id,
    })
}

/// A complete transaction, or an instruction to discard the snapshot.
pub enum ChangeBatch {
    /// Apply together, then persist the cursor for reconnects.
    Saved {
        /// Opaque position immediately after this group.
        cursor: String,
        /// All changes in this group visible to the caller.
        changes: Vec<Change>,
    },
    /// The server cannot continue from this cursor. Read a fresh snapshot.
    Reset,
}

/// An incremental, bounded reader for the cursor-based stream.
pub struct Changes {
    stream: Frames,
    group: Group,
}

#[derive(Default)]
struct Group {
    cursor: Option<String>,
    changes: Vec<Change>,
    bytes: usize,
}

impl Changes {
    /// Return one complete group. On EOF discard any incomplete group and
    /// reconnect using the last successfully applied cursor.
    pub async fn next(&mut self) -> Result<Option<ChangeBatch>> {
        while let Some(frame) = self.stream.frame().await? {
            if frame.kind == "reset" {
                serde_json::from_str::<Reset>(&frame.data).map_err(|_| Error::InvalidEvent)?;
                self.group = Group::default();
                return Ok(Some(ChangeBatch::Reset));
            }
            let group = &mut self.group;
            group.bytes += frame.data.len();
            if group.bytes > MAX_CHANGE_BYTES || group.changes.len() >= MAX_CHANGES {
                return Err(Error::ResponseTooLarge(MAX_CHANGE_BYTES));
            }
            let event: ChangeEvent =
                serde_json::from_str(&frame.data).map_err(|_| Error::InvalidEvent)?;
            if event.change.name() != frame.kind
                || event.cursor.is_empty()
                || group.cursor.get_or_insert_with(|| event.cursor.clone()) != &event.cursor
            {
                return Err(Error::InvalidEvent);
            }
            group.changes.push(event.change);
            if let Some(cursor) = frame.id {
                if cursor != event.cursor {
                    return Err(Error::InvalidEvent);
                }
                let changes = std::mem::take(&mut self.group).changes;
                return Ok(Some(ChangeBatch::Saved { cursor, changes }));
            }
        }
        self.group = Group::default();
        Ok(None)
    }
}
