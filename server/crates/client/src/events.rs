//! Decode legacy notifications and complete groups of resumable changes.

use super::{Client, Error, Result, body};
use bytes::Bytes;
use miso_protocol::{
    Change, ChangeEvent, MAX_CHANGE_BYTES, MAX_CHANGES, Refresh, Reset, TextDelta,
};
use reqwest::{Method, Response, header::CONTENT_TYPE};

const MAX_EVENT: usize = 16 * 1024;

/// A refresh hint or live message text from the server.
pub enum Event {
    /// Initial connection or reconnection. Refresh all permitted state.
    Ready,
    /// A project or the whole view may have changed.
    Changed(Refresh),
    /// Append at the message's UTF-8 byte offset. Skip bytes already received
    /// and read the conversation again on a gap.
    Text(TextDelta),
}

/// A stream of raw SSE bytes, including comments and keepalives.
pub struct EventBytes(Response);

impl EventBytes {
    /// Read the next transport chunk. An event may cross chunk boundaries.
    pub async fn next_chunk(&mut self) -> Result<Option<Bytes>> {
        Ok(self.0.chunk().await?)
    }
}

/// An incremental decoder for the server's UTF-8 event stream.
pub struct Events {
    stream: EventBytes,
    chunk: Bytes,
    pending: Vec<u8>,
}

impl Client {
    /// Subscribe to v1 notifications. On EOF, resubscribe and refresh on
    /// [`Event::Ready`]. No command or cursor is replayed automatically.
    pub async fn events(&self) -> Result<Events> {
        Ok(Events::new(self.event_bytes(false).await?))
    }

    /// Like [`Self::events`], with [`Event::Text`] in place of refresh hints
    /// for new message text.
    pub async fn events_with_text(&self) -> Result<Events> {
        Ok(Events::new(self.event_bytes(true).await?))
    }

    /// Relay raw server-sent events, including live text when requested
    /// with `miso api events --text`.
    pub async fn event_bytes(&self, text: bool) -> Result<EventBytes> {
        let mut request = self.endpoint(Method::GET, "events");
        if text {
            request = request.query(&[("text", true)]);
        }
        self.stream(request).await
    }

    /// Relay raw server-sent changes after a snapshot or complete group.
    pub async fn change_bytes(&self, after: &str) -> Result<EventBytes> {
        self.stream(
            self.endpoint(Method::GET, "events")
                .query(&[("after", after)]),
        )
        .await
    }

    /// Follow a workspace or conversation snapshot. The caller owns the
    /// last applied cursor and decides when to reconnect.
    pub async fn events_after(&self, after: &str) -> Result<Changes> {
        Ok(Changes {
            stream: Events::new(self.change_bytes(after).await?),
            group: Group::default(),
        })
    }

    async fn stream(&self, request: reqwest::RequestBuilder) -> Result<EventBytes> {
        let response = request.send().await?;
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
}

impl Events {
    fn new(stream: EventBytes) -> Self {
        Self {
            stream,
            chunk: Bytes::new(),
            pending: Vec::new(),
        }
    }

    /// Read the next complete notification, skipping keepalives and unknown
    /// event names. Discard a partial event on disconnect.
    pub async fn next(&mut self) -> Result<Option<Event>> {
        while let Some(frame) = self.frame(MAX_EVENT).await? {
            if let Some(event) = decode(frame)? {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    async fn frame(&mut self, limit: usize) -> Result<Option<Fields>> {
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
            if len > limit - self.pending.len() {
                return Err(Error::ResponseTooLarge(limit));
            }
            self.pending.extend_from_slice(&self.chunk.split_to(len));
            if self.pending.ends_with(b"\n\n") || self.pending.ends_with(b"\n\r\n") {
                let fields = fields(&self.pending);
                self.pending.clear();
                let fields = fields?;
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

fn decode(Fields { kind, data, .. }: Fields) -> Result<Option<Event>> {
    let event = match kind.as_str() {
        "ready" => return Ok(Some(Event::Ready)),
        "changed" => super::response::decode(data.as_bytes()).map(Event::Changed),
        "text" => super::response::decode(data.as_bytes()).map(Event::Text),
        _ => return Ok(None),
    };
    event.map(Some).map_err(|_| Error::InvalidEvent)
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
    stream: Events,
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
        while let Some(frame) = self.stream.frame(MAX_CHANGE_BYTES + 1024).await? {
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
