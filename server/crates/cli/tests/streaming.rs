//! Follow the scripted agent through the public event and snapshot endpoints.
#[path = "support/json.rs"]
mod requests;
mod support;

#[path = "support/events.rs"]
mod events;
use events::Events;
use miso_protocol::TextDelta;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use support::Server;
use tempfile::tempdir;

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

    async fn events(&self, token: &str) -> Events {
        Events::open(&self.http, &self.base, token).await
    }
}

impl Events {
    async fn started(&mut self, receipt: &Value) -> Value {
        let group = self.next().await.unwrap();
        assert_eq!(group[0]["type"], "thread");
        assert_eq!(group[0]["thread"]["threadId"], receipt["threadId"]);
        assert_eq!(group[0]["thread"]["turnId"], receipt["turnId"]);
        assert_eq!(group[0]["thread"]["status"], "running");
        group[0]["thread"]["projectId"].clone()
    }

    async fn text(&mut self) -> TextDelta {
        delta(self.next().await.unwrap())
    }
}

fn delta(group: Vec<Value>) -> TextDelta {
    assert_eq!(group.len(), 1);
    let event: miso_protocol::ChangeEvent =
        serde_json::from_value(group.into_iter().next().unwrap()).unwrap();
    let miso_protocol::Change::Text { delta, .. } = event.change else {
        panic!("expected live text")
    };
    delta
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
            let group = stream.next().await.expect("stream ended during reply");
            if group[0]["type"] == "text" {
                self.append(receipt, delta(group));
                continue;
            }
            let thread = &group[0]["thread"];
            assert_eq!(thread["turnId"], receipt["turnId"]);
            if status == "cancelled" && thread["status"] == "stopping" {
                continue;
            }
            assert_eq!(thread["status"], status);
            let view = server.read(receipt).await;
            assert_eq!(view["thread"], *thread);
            self.check(&view);
            return view;
        }
    }
}

#[tokio::test]
async fn live_text_advances_across_readers_with_few_saves() {
    let root = tempdir().unwrap();
    let mut server = Server::boot(root.path()).await;
    let mut stream = server.events(&server.owner).await;
    // Use an ordinary echo to get a revision before all writes for the measured turn.
    let echo = server.begin("stream 8 0 1", None).await;
    stream.started(&echo).await;
    let mut message = Message::default();
    let before = message
        .finish(&mut stream, &server, &echo, "completed")
        .await;
    assert_eq!(message.text, "stream 8 0 1");

    let receipt = server.begin("stream 8000 60 15", None).await;
    stream.started(&receipt).await;
    let mut message = Message::default();
    message.through(&mut stream, &receipt, 60).await;
    let mut observer = server.events(&server.owner).await;
    let mut previous = message.text.len();
    let mut advances = 0;
    while advances < 2 {
        let piece = observer.text().await;
        assert_eq!(piece.thread_id, receipt["threadId"]);
        let view = server.read(&receipt).await;
        assert_eq!(view["thread"]["status"], "running");
        let size = assistant(&view)["text"].as_str().unwrap().len();
        assert!(size >= piece.offset as usize + piece.text.len());
        // A read can already contain several more pieces.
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
    let mut stream = server.events(&server.owner).await;
    let receipt = server.begin("stream 30000 30000 0", None).await;
    stream.started(&receipt).await;
    let mut message = Message::default();
    message
        .finish(&mut stream, &server, &receipt, "completed")
        .await;
    assert_eq!(message.text.len(), 30000);
    assert!(message.text.contains('🍣'));
    server.child.kill().await.unwrap();
}

async fn resume(server: &Server, receipt: &Value, cached: &Value) -> (Events, Message) {
    // Replay from a cached read, then force overlap with a newer snapshot
    // by holding the first delta until that snapshot arrives.
    let prefix = assistant(cached)["text"].as_str().unwrap();
    let mut stream = Events::after(
        &server.http,
        &server.base,
        &server.owner,
        cached["cursor"].as_str().unwrap(),
    )
    .await;
    let queued = stream.text().await;
    assert_eq!(queued.offset as usize, prefix.len());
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
    let mut observer = server.events(&server.owner).await;
    let receipt = server.begin("stream 6000 60 12", None).await;
    observer.started(&receipt).await;
    let mut all = Message::default();
    all.through(&mut observer, &receipt, 600).await;
    let cached = server.read(&receipt).await;
    let prefix = assistant(&cached)["text"].as_str().unwrap();
    assert!(prefix.starts_with(&all.text));
    let (mut stream, mut message) = resume(&server, &receipt, &cached).await;
    let target = message.text.len() + 600;
    message.through(&mut stream, &receipt, target).await;
    let cached = server.read(&receipt).await;
    let prefix = assistant(&cached)["text"].as_str().unwrap();
    assert!(prefix.starts_with(&message.text));
    drop(stream);

    // Wait for actual progress while the subscriber is disconnected.
    all.through(&mut observer, &receipt, prefix.len() + 600)
        .await;
    assert!(all.text.starts_with(prefix));
    let (mut stream, mut resumed) = resume(&server, &receipt, &cached).await;
    assert!(resumed.text.starts_with(&all.text));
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
    let mut stream = server.events(&server.owner).await;
    let receipt = server.begin("stream 600 60 5000", None).await;
    stream.started(&receipt).await;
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

    let mut stream = server.events(&server.owner).await;
    let receipt = server.begin("stream 1200 60 10 fail", None).await;
    stream.started(&receipt).await;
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
    let mut stream = server.events(&server.owner).await;
    let receipt = server.begin("stream 12000 60 30", None).await;
    stream.started(&receipt).await;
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
    let mut restricted = server.events(other["token"].as_str().unwrap()).await;
    let mut reader = server.events(token).await;
    let mut owner = server.events(&server.owner).await;
    let receipt = server.begin("stream 180 60 350", Some(&a)).await;
    assert_eq!(reader.started(&receipt).await, a);
    assert_eq!(owner.started(&receipt).await, a);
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
    assert!(reader.next().await.is_none());
    server
        .reject_as(token, "thread.list", json!({}), "unauthorized")
        .await;

    // A visible turn marks the end of the interval in which B must see nothing.
    let visible = server.begin("stream 60 60 0", Some(&b)).await;
    assert_eq!(restricted.started(&visible).await, b);
    let mut message = Message::default();
    message
        .finish(&mut restricted, &server, &visible, "completed")
        .await;
    assert_eq!(message.text.len(), 60);
    server.child.kill().await.unwrap();
}
