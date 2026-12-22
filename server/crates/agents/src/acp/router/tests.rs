//! Real bounded wire tasks with an in-memory, explicitly ordered ACP peer.
use super::*;
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, DuplexStream, duplex, split},
    time::{advance, timeout},
};

struct Fixture {
    router: Router,
    peer: BufReader<DuplexStream>,
}

fn request(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})
}

fn reply(id: u64, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn update(id: &str, text: &str) -> Value {
    json!({"jsonrpc":"2.0","method":"session/update","params":{
        "sessionId":id,"update":{"sessionUpdate":"agent_message_chunk",
        "content":{"type":"text","text":text}}
    }})
}

fn prompt(id: &str) -> Value {
    request("session/prompt", json!({"sessionId":id,"prompt":[]}))
}

fn done(id: u64) -> Value {
    reply(id, json!({"stopReason":"end_turn"}))
}

async fn next(route: &mut Route) -> io::Result<Value> {
    timeout(Duration::from_secs(3), route.recv()).await.unwrap()
}

impl Fixture {
    async fn new() -> Self {
        let (client, peer) = duplex(8192);
        let (reader, input) = split(client);
        let mut io = Self {
            router: Router::connect(input, BufReader::new(reader)),
            peer: BufReader::new(peer),
        };
        let mut init = io.router.route("", None).unwrap();
        assert!(io.router.route("", None).is_err());
        assert!(io.router.route("a", None).is_err());
        let caps = json!({"protocolVersion":1,"clientCapabilities":{}});
        let id = io
            .submit(&mut init, request("initialize", caps.clone()))
            .await;
        io.write(reply(id, caps.clone())).await;
        assert_eq!(next(&mut init).await.unwrap(), reply(7, caps));
        assert!(init.send(prompt("not-a-chat")).await.is_err());
        io
    }

    async fn write(&mut self, frame: Value) {
        let mut bytes = serde_json::to_vec(&frame).unwrap();
        bytes.push(b'\n');
        self.peer.write_all(&bytes).await.unwrap();
    }

    async fn read(&mut self) -> Value {
        let mut line = String::new();
        timeout(Duration::from_secs(3), self.peer.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn submit(&mut self, route: &mut Route, mut command: Value) -> u64 {
        route.send(command.clone()).await.unwrap();
        let packet = self.read().await;
        command["id"] = packet["id"].clone();
        assert_eq!(command, packet);
        packet["id"].as_u64().unwrap()
    }

    async fn open(&mut self, thread: &str, native: &str) -> Route {
        let mut route = self.router.route(thread, None).unwrap();
        let id = self
            .submit(&mut route, request("session/new", json!({"mcpServers":[]})))
            .await;
        let result = json!({"sessionId":native});
        self.write(reply(id, result.clone())).await;
        assert_eq!(next(&mut route).await.unwrap(), reply(7, result));
        route
    }
}

#[tokio::test]
async fn four_live_chats_reserve_distinct_sessions_and_bound_membership() {
    let mut io = Fixture::new().await;
    let mut chats = Vec::new();
    for thread in ["A", "B", "C", "D"] {
        let mut route = io.router.route(thread, None).unwrap();
        let call = io
            .submit(&mut route, request("session/new", json!({})))
            .await;
        chats.push((thread, route, call));
    }
    assert!(io.router.route("E", None).is_err());
    for (thread, _, call) in chats.iter().rev() {
        io.write(reply(*call, json!({"sessionId":thread}))).await;
    }
    for (thread, route, call) in &mut chats {
        assert_eq!(next(route).await.unwrap()["result"]["sessionId"], *thread);
        *call = io.submit(route, prompt(thread)).await;
    }
    for (thread, _, call) in chats.iter().rev() {
        io.write(update(thread, thread)).await;
        io.write(done(*call)).await;
    }
    for (thread, mut route, _) in chats {
        assert_eq!(next(&mut route).await.unwrap(), update(thread, thread));
        assert_eq!(next(&mut route).await.unwrap(), done(7));
    }
    assert!(io.router.route("E", None).is_err());
    assert!(io.router.route("A", Some("A")).is_ok());
}

#[tokio::test]
async fn identical_local_ids_interleaved_updates_and_reversed_replies_stay_isolated() {
    let mut io = Fixture::new().await;
    let mut a = io.open("a", "A").await;
    let mut b = io.open("b", "B").await;
    assert!(io.router.route("a", Some("A")).is_err());
    assert!(a.send(prompt("B")).await.is_err());
    let x = io.submit(&mut a, prompt("A")).await;
    let y = io.submit(&mut b, prompt("B")).await;
    assert_ne!(x, y);
    io.write(update("B", "for B")).await;
    io.write(update("unknown", "unrelated")).await;
    io.write(done(y)).await;
    io.write(update("B", "late")).await;
    io.write(update("A", "for A")).await;
    io.write(done(x)).await;
    assert_eq!(next(&mut a).await.unwrap(), update("A", "for A"));
    assert_eq!(next(&mut a).await.unwrap(), done(7));
    assert_eq!(next(&mut b).await.unwrap(), update("B", "for B"));
    assert_eq!(next(&mut b).await.unwrap(), done(7));
    assert!(b.send(prompt("B")).await.is_err());
    drop(b);
    assert!(io.router.route("c", Some("B")).is_err());
    assert!(io.router.route("b", Some("A")).is_err());
    let mut b = io.router.route("b", Some("B")).unwrap();
    let z = io.submit(&mut b, prompt("B")).await;
    assert_ne!(z, y);
    io.write(done(z)).await;
    assert_eq!(next(&mut b).await.unwrap(), done(7));
}

#[tokio::test]
async fn restore_reserves_identity_before_replay_and_denies_every_host_request() {
    let mut io = Fixture::new().await;
    let mut a = io.router.route("a", Some("A")).unwrap();
    assert!(io.router.route("b", Some("A")).is_err());
    assert!(a.send(prompt("A")).await.is_err());
    assert!(
        a.send(request("session/resume", json!({"sessionId":"other"})))
            .await
            .is_err()
    );
    let load = io
        .submit(&mut a, request("session/load", json!({"sessionId":"A"})))
        .await;
    io.write(update("A", "replay")).await;
    io.write(request("fs/read_text_file", json!({"sessionId":"A"})))
        .await;
    assert_eq!(io.read().await["error"]["code"], -32601);
    io.write(reply(load, json!({}))).await;
    assert_eq!(next(&mut a).await.unwrap(), reply(7, json!({})));
    let active = io.submit(&mut a, prompt("A")).await;
    for id in ["A", "other"] {
        // Provider request IDs and client RPC IDs are independent.
        let mut ask = request("session/request_permission", json!({"sessionId":id}));
        ask["id"] = json!(active);
        io.write(ask).await;
        assert_eq!(
            io.read().await,
            reply(active, json!({"outcome":{"outcome":"cancelled"}}))
        );
    }
    io.write(done(active)).await;
    assert_eq!(next(&mut a).await.unwrap(), done(7));
}

#[tokio::test]
async fn dropping_a_setup_route_does_not_cancel_or_release_its_pending_identity() {
    let mut io = Fixture::new().await;
    let mut a = io.router.route("a", None).unwrap();
    let open = io.submit(&mut a, request("session/new", json!({}))).await;
    drop(a);
    assert!(io.router.route("a", None).is_err());
    io.write(reply(open, json!({"sessionId":"A"}))).await;
    io.write(update("A", "abandoned")).await;
    let _b = io.open("b", "B").await;
    assert!(io.router.route("c", Some("A")).is_err());
    assert!(io.router.alive());
}

#[tokio::test]
async fn duplicate_new_session_or_switched_resume_invalidates_the_worker() {
    for saved in [None, Some("B")] {
        let mut io = Fixture::new().await;
        let old = io.open("a", "A").await;
        drop(old);
        let mut b = io.router.route("b", saved).unwrap();
        let open = if saved.is_some() {
            request("session/resume", json!({"sessionId":"B"}))
        } else {
            request("session/new", json!({}))
        };
        let wire = io.submit(&mut b, open).await;
        io.write(reply(wire, json!({"sessionId":"A"}))).await;
        assert_eq!(
            next(&mut b).await.unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert!(!io.router.alive());
    }
}

#[tokio::test]
async fn cancellation_requires_a_terminal_reply_for_the_same_session() {
    for result in [
        json!({"stopReason":"pending"}),
        json!({"stopReason":"cancelled","sessionId":"B"}),
    ] {
        let mut io = Fixture::new().await;
        let mut a = io.open("a", "A").await;
        let mut b = io.open("b", "B").await;
        let x = io.submit(&mut a, prompt("A")).await;
        drop(a);
        assert_eq!(io.read().await["method"], "session/cancel");
        io.write(reply(x, result)).await;
        assert_eq!(
            next(&mut b).await.unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert!(!io.router.alive());
    }
}

#[tokio::test(start_paused = true)]
async fn cancel_drains_only_the_matching_prompt_and_preserves_siblings() {
    let mut io = Fixture::new().await;
    let mut a = io.open("a", "A").await;
    let mut b = io.open("b", "B").await;
    let x = io.submit(&mut a, prompt("A")).await;
    let y = io.submit(&mut b, prompt("B")).await;
    drop(a);
    assert_eq!(
        io.read().await,
        json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"A"}})
    );
    assert!(io.router.route("a", Some("A")).is_err());
    io.write(update("A", "stopped")).await;
    io.write(reply(x, json!({"stopReason":"cancelled"}))).await;
    io.write(update("B", "still live")).await;
    assert_eq!(next(&mut b).await.unwrap(), update("B", "still live"));
    let mut a = io.router.route("a", Some("A")).unwrap();
    let replacement = io.submit(&mut a, prompt("A")).await;
    advance(CANCEL_TIMEOUT + Duration::from_secs(1)).await;
    io.write(done(y)).await;
    io.write(done(replacement)).await;
    assert_eq!(next(&mut b).await.unwrap(), done(7));
    assert_eq!(next(&mut a).await.unwrap(), done(7));
    assert!(io.router.alive());
}

#[tokio::test(start_paused = true)]
async fn unanswered_cancel_stops_the_worker_even_if_a_sibling_finished() {
    let mut io = Fixture::new().await;
    let mut a = io.open("a", "A").await;
    let mut b = io.open("b", "B").await;
    io.submit(&mut a, prompt("A")).await;
    let y = io.submit(&mut b, prompt("B")).await;
    drop(a);
    assert_eq!(io.read().await["method"], "session/cancel");
    io.write(done(y)).await;
    assert_eq!(next(&mut b).await.unwrap(), done(7));
    advance(CANCEL_TIMEOUT + Duration::from_secs(1)).await;
    assert_eq!(next(&mut b).await.unwrap_err().kind(), ErrorKind::TimedOut);
    assert!(!io.router.alive());
}

#[tokio::test]
async fn queued_prompt_is_never_written_after_its_route_drops() {
    use futures_util::FutureExt;
    let mut io = Fixture::new().await;
    let mut a = io.open("a", "A").await;
    // The writer task cannot run before the next yield.
    assert!(a.send(prompt("A")).now_or_never().is_none());
    drop(a);
    let mut b = io.open("b", "B").await;
    let id = io.submit(&mut b, prompt("B")).await;
    io.write(done(id)).await;
    assert_eq!(next(&mut b).await.unwrap(), done(7));
}

#[tokio::test]
async fn slow_reader_overflow_cancels_its_own_turn() {
    let mut io = Fixture::new().await;
    let mut a = io.open("a", "A").await;
    let mut b = io.open("b", "B").await;
    let x = io.submit(&mut a, prompt("A")).await;
    let y = io.submit(&mut b, prompt("B")).await;
    // Charge the exact byte limit without allocating a giant test string.
    io.router
        .0
        .receive(update("A", "burst"), INBOX_BYTES)
        .unwrap();
    io.router.0.receive(update("A", "overflow"), 1).unwrap();
    assert_eq!(io.read().await["params"]["sessionId"], "A");
    assert!(next(&mut a).await.is_err());
    io.write(reply(x, json!({"stopReason":"cancelled"}))).await;
    io.write(done(y)).await;
    assert_eq!(next(&mut b).await.unwrap(), done(7));
}
