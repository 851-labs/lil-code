//! Follow the scripted agent through the public event and snapshot endpoints.
#[path = "support/json.rs"]
mod requests;
mod support;

use futures_util::TryStreamExt;
use miso_protocol::TextDelta;
use serde_json::{Value, json};
use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};
use support::Server;
use tempfile::tempdir;
use tokio::io::{AsyncBufRead, AsyncBufReadExt};
use tokio_util::io::StreamReader;

impl Server {
    async fn boot(root: &Path) -> Self {
        let command = Self::command(&root.join("profile"));
        Self::spawn(
            command,
            "disposable streaming profile",
            Duration::from_secs(10),
        )
        .await
    }

    async fn begin(&self, prompt: &str, project: Option<&Value>) -> Value {
        self.ok(
            "thread.start",
            json!({
                "requestId":uuid::Uuid::new_v4().to_string(), "agent":"fake",
                "prompt":prompt, "projectId":project
            }),
        )
        .await
    }

    async fn read(&self, receipt: &Value) -> Value {
        let view = self
            .ok("thread.read", json!({"threadId":receipt["threadId"]}))
            .await;
        assert_eq!(view["thread"]["turnId"], receipt["turnId"]);
        assert_eq!(view["turns"][0]["turnId"], receipt["turnId"]);
        assert_eq!(view["turns"][0]["status"], view["thread"]["status"]);
        view
    }

    async fn project(&self, root: &Path, name: &str) -> Value {
        let path = root.join(name);
        fs::create_dir(&path).unwrap();
        self.ok("project.register", json!({"requestId":name,"path":path}))
            .await["projectId"]
            .clone()
    }

    async fn reader(&self, project: &Value) -> Value {
        self.ok(
            "client.issue",
            json!({
                "requestId":uuid::Uuid::new_v4().to_string(), "projectId":project, "scopes":["read"]
            }),
        )
        .await
    }

    async fn events(&self, token: &str, text: bool) -> Events {
        let query = if text { "?text=true" } else { "" };
        let bytes = self
            .http
            .get(format!("{}/v1/events{query}", self.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .bytes_stream()
            .map_err(io::Error::other);
        let mut events = Events(Box::new(StreamReader::new(bytes)));
        assert_eq!(events.next().await, Some(Frame::Ready));
        events
    }
}

#[derive(Debug, PartialEq)]
enum Frame {
    Ready,
    Changed(Value),
    Text(TextDelta),
}

struct Events(Box<dyn AsyncBufRead + Unpin>);

impl Events {
    // Count the whole SSE frame, including JSON escapes and the blank line.
    // HTTP chunks may end anywhere, even inside a character.
    async fn next(&mut self) -> Option<Frame> {
        let mut frame = String::new();
        loop {
            let count = self.0.read_line(&mut frame).await.unwrap();
            if count == 0 {
                assert!(frame.is_empty(), "partial event at EOF");
                return None;
            }
            assert!(frame.len() <= 16 * 1024, "oversized event");
            if !frame.ends_with("\n\n") && !frame.ends_with("\r\n\r\n") {
                continue;
            }
            if frame.starts_with(':') {
                frame.clear();
                continue;
            }
            let field = |prefix: &str| {
                frame
                    .lines()
                    .find_map(|line| line.strip_prefix(prefix))
                    .unwrap()
            };
            let data = field("data:");
            return Some(match field("event:").trim() {
                "ready" => Frame::Ready,
                "changed" => Frame::Changed(serde_json::from_str(data).unwrap()),
                "text" => Frame::Text(serde_json::from_str(data).unwrap()),
                name => panic!("unexpected event {name}"),
            });
        }
    }

    async fn changed(&mut self) -> Value {
        let Some(Frame::Changed(hint)) = self.next().await else {
            panic!("expected a refresh hint")
        };
        hint
    }

    async fn text(&mut self) -> TextDelta {
        let Some(Frame::Text(delta)) = self.next().await else {
            panic!("expected text without an intervening hint")
        };
        delta
    }
}

fn assistant(view: &Value) -> &Value {
    let items = view["entries"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1]["role"], "assistant");
    assert_eq!(items[1]["position"], 2);
    &items[1]
}

#[derive(Default)]
struct Message {
    id: Option<String>,
    text: String,
    next_offset: Option<usize>,
}

impl Message {
    fn append(&mut self, receipt: &Value, delta: TextDelta) {
        assert_eq!(receipt["threadId"], delta.thread_id);
        assert_eq!(receipt["turnId"], delta.turn_id);
        assert_eq!(delta.position, 2);
        assert!(!delta.entry_id.is_empty() && !delta.text.is_empty());
        assert_eq!(
            self.id.get_or_insert_with(|| delta.entry_id.clone()),
            &delta.entry_id
        );
        let offset = usize::try_from(delta.offset).unwrap();
        if let Some(next) = self.next_offset {
            assert_eq!(offset, next, "gap or repeat on one connection");
        }
        let end = offset + delta.text.len();
        self.next_offset = Some(end);
        // Events queued during thread.read can already be in that snapshot.
        assert!(offset <= self.text.len(), "missing text after snapshot");
        if offset < self.text.len() {
            assert_eq!(&self.text[offset..end], delta.text);
        } else {
            self.text.push_str(&delta.text);
        }
    }

    async fn through(&mut self, stream: &mut Events, receipt: &Value, bytes: usize) {
        while self.text.len() < bytes {
            self.append(receipt, stream.text().await);
        }
    }

    fn check(&self, view: &Value) {
        let item = assistant(view);
        assert_eq!(item["entryId"].as_str(), self.id.as_deref());
        assert_eq!(item["text"], self.text);
    }

    async fn finish(
        &mut self,
        stream: &mut Events,
        server: &Server,
        receipt: &Value,
        status: &str,
    ) -> Value {
        loop {
            match stream.next().await.expect("stream ended during reply") {
                Frame::Text(delta) => self.append(receipt, delta),
                Frame::Changed(_) => {
                    let view = server.read(receipt).await;
                    if status == "cancelled" && view["thread"]["status"] == "stopping" {
                        continue;
                    }
                    assert_eq!(view["thread"]["status"], status);
                    self.check(&view);
                    return view;
                }
                Frame::Ready => panic!("second ready event"),
            }
        }
    }
}

#[tokio::test]
async fn text_replaces_hints_only_for_subscribers_that_requested_it() {
    let root = tempdir().unwrap();
    let mut server = Server::boot(root.path()).await;
    let mut stream = server.events(&server.owner, true).await;
    // Use an ordinary echo to get a revision before all writes for the measured turn.
    let echo = server.begin("stream 8 0 1", None).await;
    stream.changed().await;
    let mut message = Message::default();
    let before = message
        .finish(&mut stream, &server, &echo, "completed")
        .await;
    assert_eq!(message.text, "stream 8 0 1");

    let receipt = server.begin("stream 8000 60 15", None).await;
    stream.changed().await;
    let mut message = Message::default();
    message.through(&mut stream, &receipt, 60).await;
    // Open after the start hint so only text can cause these refreshes.
    let mut plain = server.events(&server.owner, false).await;
    let mut previous = message.text.len();
    let mut advances = 0;
    while advances < 2 {
        assert_eq!(plain.changed().await, json!({}));
        let view = server.read(&receipt).await;
        assert_eq!(view["thread"]["status"], "running");
        let size = assistant(&view)["text"].as_str().unwrap().len();
        // A read can already contain several queued hints' worth of text.
        if size > previous {
            advances += 1;
            previous = size;
        }
    }
    let done = message
        .finish(&mut stream, &server, &receipt, "completed")
        .await;
    assert_eq!(message.text.len(), 8000);
    assert!(message.text.contains('🍣'));
    // Start writes thread, turn and user item. Finish writes thread, turn and patch.
    let saves = done["seq"].as_i64().unwrap() - before["seq"].as_i64().unwrap() - 6;
    assert!((1..=5).contains(&saves), "{saves} message saves");
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn one_large_piece_fits_in_multiple_utf8_frames() {
    let root = tempdir().unwrap();
    let mut server = Server::boot(root.path()).await;
    let mut stream = server.events(&server.owner, true).await;
    let receipt = server.begin("stream 30000 30000 0", None).await;
    stream.changed().await;
    let mut message = Message::default();
    message
        .finish(&mut stream, &server, &receipt, "completed")
        .await;
    assert_eq!(message.text.len(), 30000);
    assert!(message.text.contains('🍣'));
    server.child.kill().await.unwrap();
}

async fn resume(server: &Server, receipt: &Value, prefix: &str) -> (Events, Message) {
    // Subscribe before refreshing the cached read. Force a real overlap by
    // holding the first event until the snapshot containing it arrives.
    let mut stream = server.events(&server.owner, true).await;
    let queued = stream.text().await;
    let view = server.read(receipt).await;
    assert_eq!(view["thread"]["status"], "running");
    let item = assistant(&view);
    let mut message = Message {
        id: Some(item["entryId"].as_str().unwrap().into()),
        text: item["text"].as_str().unwrap().into(),
        next_offset: None,
    };
    assert!(message.text.starts_with(prefix));
    let size = message.text.len();
    message.append(receipt, queued);
    assert_eq!(message.text.len(), size);
    (stream, message)
}

#[tokio::test]
async fn join_and_reconnect_during_the_same_reply() {
    let root = tempdir().unwrap();
    let mut server = Server::boot(root.path()).await;
    let mut observer = server.events(&server.owner, true).await;
    let receipt = server.begin("stream 6000 60 12", None).await;
    observer.changed().await;
    let mut all = Message::default();
    all.through(&mut observer, &receipt, 600).await;
    let cached = server.read(&receipt).await;
    let prefix = assistant(&cached)["text"].as_str().unwrap();
    assert!(prefix.starts_with(&all.text));
    let (mut stream, mut message) = resume(&server, &receipt, prefix).await;
    let target = message.text.len() + 600;
    message.through(&mut stream, &receipt, target).await;
    drop(stream);

    // Wait for actual progress while the subscriber is disconnected.
    all.through(&mut observer, &receipt, message.text.len() + 600)
        .await;
    assert!(all.text.starts_with(&message.text));
    let (mut stream, mut resumed) = resume(&server, &receipt, &all.text).await;
    assert_eq!(resumed.id, message.id);
    resumed
        .finish(&mut stream, &server, &receipt, "completed")
        .await;
    all.finish(&mut observer, &server, &receipt, "completed")
        .await;
    assert_eq!(all.text.len(), 6000);
    assert_eq!(resumed.text, all.text);
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn cancellation_and_failure_save_the_partial_reply() {
    let root = tempdir().unwrap();
    let mut server = Server::boot(root.path()).await;
    let mut stream = server.events(&server.owner, true).await;
    let receipt = server.begin("stream 600 60 5000", None).await;
    stream.changed().await;
    let mut message = Message::default();
    message.through(&mut stream, &receipt, 60).await;
    let mut cancel = receipt.clone();
    cancel["requestId"] = json!("stop");
    server.ok("turn.cancel", cancel.clone()).await;
    tokio::time::timeout(
        Duration::from_secs(2),
        message.finish(&mut stream, &server, &receipt, "cancelled"),
    )
    .await
    .expect("cancellation waited for the next piece");
    assert_eq!(message.text.len(), 60);
    cancel["requestId"] = json!("late");
    server.reject("turn.cancel", cancel, "stale_turn").await;
    drop(stream);

    let mut stream = server.events(&server.owner, true).await;
    let receipt = server.begin("stream 1200 60 10 fail", None).await;
    stream.changed().await;
    let mut message = Message::default();
    let view = message
        .finish(&mut stream, &server, &receipt, "failed")
        .await;
    assert_eq!(view["turns"][0]["error"], "worker_failed");
    assert_eq!(message.text.len(), 600);
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn restart_loses_at_most_about_a_second_and_interrupts_the_turn() {
    let root = tempdir().unwrap();
    let mut server = Server::boot(root.path()).await;
    let mut stream = server.events(&server.owner, true).await;
    let receipt = server.begin("stream 12000 60 30", None).await;
    stream.changed().await;
    let mut seen = Message::default();
    let mut arrivals = Vec::new();
    while seen.text.len() < 82 * 60 {
        seen.append(&receipt, stream.text().await);
        arrivals.push((Instant::now(), seen.text.len()));
    }
    let stopped = Instant::now();
    server.child.kill().await.unwrap();
    drop(stream);

    let mut restarted = Server::boot(root.path()).await;
    let view = restarted.read(&receipt).await;
    assert_eq!(view["thread"]["status"], "interrupted");
    assert_eq!(view["turns"][0]["error"], "worker_lost");
    let saved = assistant(&view);
    assert_eq!(saved["entryId"].as_str(), seen.id.as_deref());
    let prefix = saved["text"].as_str().unwrap();
    assert!(seen.text.starts_with(prefix));
    // Allow 200 ms for scheduling the one-second save on a busy host.
    for (received, bytes) in arrivals {
        if stopped.duration_since(received) > Duration::from_millis(1200) {
            assert!(
                prefix.len() >= bytes,
                "lost text older than the save interval"
            );
        }
    }
    restarted.child.kill().await.unwrap();
}

#[tokio::test]
async fn project_scope_and_revocation_apply_to_live_text() {
    let root = tempdir().unwrap();
    let mut server = Server::boot(root.path()).await;
    let a = server.project(root.path(), "a").await;
    let b = server.project(root.path(), "b").await;
    let grant = server.reader(&a).await;
    let token = grant["token"].as_str().unwrap();
    let other = server.reader(&b).await;
    let mut restricted = server.events(other["token"].as_str().unwrap(), true).await;
    let mut reader = server.events(token, true).await;
    let mut owner = server.events(&server.owner, true).await;
    let receipt = server.begin("stream 180 60 350", Some(&a)).await;
    assert_eq!(reader.changed().await, json!({"projectId":a}));
    owner.changed().await;
    let first = reader.text().await;
    assert_eq!(first, owner.text().await);
    server
        .ok(
            "client.revoke",
            json!({
                "requestId":"revoke","clientId":grant["clientId"]
            }),
        )
        .await;
    let mut message = Message::default();
    message.append(&receipt, first);
    message
        .finish(&mut owner, &server, &receipt, "completed")
        .await;
    assert_eq!(message.text.len(), 180);
    assert_eq!(reader.next().await, None);
    server
        .reject_as(token, "thread.list", json!({}), "unauthorized")
        .await;

    // A visible turn marks the end of the interval in which B must see nothing.
    let visible = server.begin("stream 60 60 0", Some(&b)).await;
    assert_eq!(restricted.changed().await, json!({"projectId":b}));
    let mut message = Message::default();
    message
        .finish(&mut restricted, &server, &visible, "completed")
        .await;
    assert_eq!(message.text.len(), 60);
    server.child.kill().await.unwrap();
}
