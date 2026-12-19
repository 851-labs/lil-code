//! One subscription per connection. EOF is a signal to reconnect and refresh.

use super::{Client, Error, Result, body};
use bytes::Bytes;
use lil_code_protocol::Refresh;
use reqwest::{Method, Response, header::CONTENT_TYPE};

const MAX_EVENT: usize = 16 * 1024;

/// The event channel sends invalidations. Read the named resources over HTTP.
pub enum Event {
    /// Initial connection or reconnection. Refresh all permitted state.
    Ready,
    /// A project or the whole view may have changed.
    Changed(Refresh),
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
        Ok(Events {
            stream: self.event_bytes().await?,
            chunk: Bytes::new(),
            pending: Vec::new(),
        })
    }

    /// Relay raw server-sent events, as in `lil-code api events`.
    pub async fn event_bytes(&self) -> Result<EventBytes> {
        let response = self.endpoint(Method::GET, "events").send().await?;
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
    /// Read the next complete notification, skipping keepalives and unknown
    /// event names. Discard a partial event on disconnect.
    pub async fn next(&mut self) -> Result<Option<Event>> {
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
            if len > MAX_EVENT - self.pending.len() {
                return Err(Error::ResponseTooLarge(MAX_EVENT));
            }
            self.pending.extend_from_slice(&self.chunk.split_to(len));
            if self.pending.ends_with(b"\n\n") || self.pending.ends_with(b"\n\r\n") {
                let event = decode(&self.pending);
                self.pending.clear();
                if let Some(event) = event? {
                    return Ok(Some(event));
                }
            } else if matches!(self.pending.as_slice(), b"\n" | b"\r\n") {
                self.pending.clear();
            }
        }
    }
}

fn decode(frame: &[u8]) -> Result<Option<Event>> {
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
            "data" => {
                data.push_str(value);
                data.push('\n');
            }
            _ => {}
        }
    }
    match kind {
        "ready" => Ok(Some(Event::Ready)),
        "changed" => {
            let hint = super::response::decode(data.as_bytes()).map_err(|_| Error::InvalidEvent)?;
            Ok(Some(Event::Changed(hint)))
        }
        _ => Ok(None),
    }
}
