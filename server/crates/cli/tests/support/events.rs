//! Read complete groups from the public SSE endpoint, retaining every JSON
//! field so tests can also check what a scoped reader sees on the wire.

use futures_util::TryStreamExt;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt};
use tokio_util::io::StreamReader;

pub(crate) struct Events(Box<dyn AsyncBufRead + Unpin + Send>);

impl Events {
    pub(crate) async fn open(http: &Client, base: &str, token: &str) -> Self {
        let view: Value = http
            .post(format!("{base}/v1/workspace.read"))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        Self::after(http, base, token, view["cursor"].as_str().unwrap()).await
    }

    pub(crate) async fn after(http: &Client, base: &str, token: &str, cursor: &str) -> Self {
        let response = http
            .get(format!("{base}/v1/events"))
            .query(&[("after", cursor)])
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/event-stream")
        );
        let bytes = response.bytes_stream().map_err(std::io::Error::other);
        let mut stream = Self(Box::new(StreamReader::new(bytes)));
        assert!(stream.frame().await.unwrap().starts_with(':'));
        stream
    }

    async fn frame(&mut self) -> Option<String> {
        let mut frame = String::new();
        while self.0.read_line(&mut frame).await.unwrap() > 0 {
            assert!(frame.len() <= miso_protocol::MAX_CHANGE_BYTES + 1024);
            if frame.ends_with("\n\n") || frame.ends_with("\r\n\r\n") {
                return Some(frame);
            }
        }
        assert!(frame.is_empty(), "partial event at EOF");
        None
    }

    pub(crate) async fn next(&mut self) -> Option<Vec<Value>> {
        let mut group: Vec<Value> = Vec::new();
        let mut bytes = 0;
        while let Some(frame) = self.frame().await {
            if frame.starts_with(':') {
                continue;
            }
            let field = |prefix: &str| {
                frame
                    .lines()
                    .find_map(|line| line.strip_prefix(prefix))
                    .map(str::trim)
            };
            let name = field("event:").unwrap();
            assert_ne!(name, "reset", "unexpected gap in test stream");
            if name == "text" {
                assert!(frame.len() <= 16 * 1024, "oversized live text frame");
            }
            let data = field("data:").unwrap();
            bytes += data.len();
            assert!(bytes <= miso_protocol::MAX_CHANGE_BYTES);
            let value: Value = serde_json::from_str(data).unwrap();
            assert_eq!(value["type"], name);
            let cursor = value["cursor"].as_str().unwrap();
            assert!(!cursor.is_empty());
            if let Some(first) = group.first() {
                assert_eq!(first["cursor"], cursor);
            }
            assert!(group.len() < miso_protocol::MAX_CHANGES);
            if let Some(id) = field("id:") {
                assert_eq!(id, cursor);
                group.push(value);
                return Some(group);
            }
            group.push(value);
        }
        assert!(group.is_empty(), "partial group at EOF");
        None
    }
}
