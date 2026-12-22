//! Real read/write tasks over in-memory pipes. No account, executable or
//! provider is involved. The tests control frame ordering explicitly.
mod preparing;
mod worker;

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

impl Fixture {
    fn new() -> Self {
        let (client, peer) = duplex(8192);
        let (reader, input) = split(client);
        Self {
            router: Router::connect(input, BufReader::new(reader)),
            peer: BufReader::new(peer),
        }
    }

    fn bound(&self, thread: &str) -> Route {
        let route = self.router.route().unwrap();
        route.binding().bind(thread).unwrap();
        route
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

    async fn submit(&mut self, route: &mut Route, command: Value) {
        route.send(command.clone()).await.unwrap();
        assert_eq!(self.read().await, command);
    }

    async fn active(&mut self, thread: &str, id: u64) -> Route {
        let mut route = self.bound(thread);
        self.submit(&mut route, start(thread, id)).await;
        self.write(ack(id)).await;
        assert_eq!(next(&mut route).await, ack(id));
        route
    }
}

fn start(thread: &str, id: u64) -> Value {
    json!({"method":"turn/start","id":id,"params":{"threadId":thread,"input":[]}})
}

fn ack(id: u64) -> Value {
    json!({"id":id,"result":{"turn":{"id":"t","status":"inProgress"}}})
}

fn delta(thread: &str) -> Value {
    json!({"method":"item/agentMessage/delta","params":{"threadId":thread,"turnId":"t","itemId":"m","delta":thread}})
}

fn done(thread: &str) -> Value {
    json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"t","status":"completed"}}})
}

fn callback(thread: &str) -> Value {
    json!({"id":7,"method":"item/tool/call","params":{"threadId":thread,"turnId":"t","callId":"tool"}})
}

async fn next(route: &mut Route) -> Value {
    timeout(Duration::from_secs(3), route.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn routes_out_of_order_replies_early_text_and_callbacks_by_owner() {
    let mut io = Fixture::new();
    let mut a = io.bound("a");
    let mut b = io.bound("b");
    assert!(b.binding().bind("a").is_err());
    io.submit(&mut a, start("a", 7)).await;
    assert!(b.send(start("b", 7)).await.is_err());
    assert!(b.send(start("a", 8)).await.is_err());
    io.submit(&mut b, start("b", 8)).await;
    // The server's callback ID exactly equals an outstanding client RPC
    // ID on another route. Both native turn IDs also happen to be equal.
    io.write(callback("b")).await;
    io.write(delta("a")).await;
    io.write(ack(8)).await;
    io.write(done("a")).await;
    io.write(ack(7)).await;
    assert_eq!(next(&mut b).await, callback("b"));
    assert_eq!(next(&mut b).await, ack(8));
    assert_eq!(next(&mut a).await, delta("a"));
    assert_eq!(next(&mut a).await, done("a"));
    assert_eq!(next(&mut a).await, ack(7));
    let result = json!({"id":7,"result":{"success":true}});
    assert!(a.send(result.clone()).await.is_err());
    io.submit(&mut b, result.clone()).await;
    assert!(b.send(result).await.is_err());
    let old = a.binding();
    old.finish();
    let mut next_a = io.bound("a");
    assert!(old.bind("a").is_err());
    old.finish();
    assert!(a.recv().await.is_err());
    io.submit(&mut next_a, start("a", 9)).await;
    io.write(delta("b")).await;
    io.write(ack(9)).await;
    assert_eq!(next(&mut next_a).await, ack(9));
    assert_eq!(next(&mut b).await, delta("b"));
}

#[tokio::test]
async fn unbound_callbacks_are_denied_and_withdrawn_questions_cannot_be_answered() {
    let mut io = Fixture::new();
    let mut a = io.active("a", 1).await;
    io.write(callback("unknown")).await;
    assert_eq!(
        io.read().await,
        json!({"id":7,"result":{"success":false,"contentItems":[]}})
    );
    let prompt = json!({"id":"question","method":"item/tool/requestUserInput","params":{"threadId":"a","turnId":"t"}});
    let withdrawal =
        json!({"method":"serverRequest/resolved","params":{"threadId":"a","requestId":"question"}});
    io.write(prompt.clone()).await;
    io.write(withdrawal.clone()).await;
    assert_eq!(next(&mut a).await, prompt);
    assert_eq!(next(&mut a).await, withdrawal);
    assert!(
        a.send(json!({"id":"question","result":{"answers":{}}}))
            .await
            .is_err()
    );
    io.submit(
        &mut a,
        json!({"id":"question","method":"turn/steer",
        "params":{"threadId":"a","expectedTurnId":"t"}}),
    )
    .await;
    let reply = json!({"id":"question","result":{"turnId":"t"}});
    io.write(reply.clone()).await;
    assert_eq!(next(&mut a).await, reply);
}

#[tokio::test]
async fn login_is_single_owner_and_auth_loss_closes_every_route_without_metadata() {
    let mut io = Fixture::new();
    let mut a = io.router.route().unwrap();
    let mut b = io.router.route().unwrap();
    io.submit(&mut a, json!({"id":1,"method":"initialize"}))
        .await;
    assert!(b.send(json!({"id":2,"method":"initialize"})).await.is_err());
    io.write(json!({"id":1,"result":{}})).await;
    assert_eq!(next(&mut a).await["id"], 1);
    io.submit(&mut a, json!({"method":"initialized"})).await;
    io.submit(
        &mut a,
        json!({"id":3,"method":"account/login/start","params":{"type":"apiKey"}}),
    )
    .await;
    let event = json!({"method":"account/login/completed","params":{"success":true}});
    io.write(event.clone()).await;
    io.write(json!({"id":3,"result":{"type":"apiKey"}})).await;
    assert_eq!(next(&mut a).await, event);
    assert_eq!(next(&mut a).await["id"], 3);
    assert!(
        b.send(json!({"id":8,"method":"account/login/start"}))
            .await
            .is_err()
    );
    io.write(
        json!({"method":"account/updated","params":{"authMode":"chatgpt","details":"private"}}),
    )
    .await;
    let lost = json!({"method":"account/updated","params":{"authMode":null}});
    assert_eq!(next(&mut b).await, lost);
    assert_eq!(next(&mut a).await, lost);
    assert!(a.recv().await.is_err());
    assert!(!io.router.alive());
    assert!(io.router.route().is_err());
}

#[tokio::test(start_paused = true)]
async fn dropping_one_route_interrupts_only_its_turn_and_denies_open_requests() {
    for terminal_first in [true, false] {
        let mut io = Fixture::new();
        let mut a = io.active("a", 5).await;
        let mut b = io.active("b", 69).await;
        io.write(callback("a")).await;
        assert_eq!(next(&mut a).await, callback("a"));
        drop(a);
        let command = io.read().await;
        assert_eq!(command["method"], "turn/interrupt");
        assert_eq!(command["params"], json!({"threadId":"a","turnId":"t"}));
        assert_eq!(
            io.read().await,
            json!({"id":7,"result":{"success":false,"contentItems":[]}})
        );
        assert!(b.binding().bind("a").is_err());
        let ack = json!({"id":command["id"],"result":{}});
        for frame in if terminal_first {
            [done("a"), ack]
        } else {
            [ack, done("a")]
        } {
            io.write(frame).await;
        }
        io.write(delta("a")).await;
        io.write(delta("b")).await;
        assert_eq!(next(&mut b).await, delta("b"));
        advance(INTERRUPT_TIMEOUT * 2).await;
        assert!(io.router.alive());
        io.write(done("b")).await;
        assert_eq!(next(&mut b).await, done("b"));
        b.binding().finish();
    }
}

#[tokio::test(start_paused = true)]
async fn missing_interrupt_reply_or_terminal_retires_the_group() {
    for missing_ack in [true, false] {
        let mut io = Fixture::new();
        let a = io.active("a", 1).await;
        let mut b = io.active("b", 2).await;
        drop(a);
        let command = io.read().await;
        if missing_ack {
            io.write(done("a")).await;
        } else {
            io.write(json!({"id":command["id"],"result":{}})).await;
        }
        io.write(delta("b")).await;
        assert_eq!(next(&mut b).await, delta("b"));
        let error = timeout(INTERRUPT_TIMEOUT * 2, b.recv())
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        assert!(!io.router.alive());
    }
}

#[tokio::test]
async fn dropping_before_turn_ack_has_no_safe_interrupt_target() {
    let mut io = Fixture::new();
    let mut a = io.bound("a");
    let mut b = io.bound("b");
    io.submit(&mut a, start("a", 5)).await;
    drop(a);
    assert!(!io.router.alive());
    assert_eq!(
        b.recv().await.unwrap_err().kind(),
        ErrorKind::ConnectionAborted
    );
    assert!(b.send(start("b", 6)).await.is_err());
}

#[tokio::test]
async fn stalled_consumer_is_bounded_and_its_peer_keeps_reading() {
    let mut io = Fixture::new();
    let mut stalled = io.active("a", 1).await;
    let mut b = io.active("b", 2).await;
    for _ in 0..=FRAMES {
        io.write(delta("a")).await;
    }
    io.write(delta("b")).await;
    assert_eq!(next(&mut b).await, delta("b"));
    assert!(stalled.recv().await.is_err());
    assert_eq!(io.read().await["method"], "turn/interrupt");
    assert!(io.router.alive());
}

#[tokio::test(start_paused = true)]
async fn canceled_receive_preserves_partial_lines_and_shutdown_wakes_blocked_io() {
    let mut io = Fixture::new();
    let mut a = io.active("a", 1).await;
    let mut b = io.bound("b");
    let line = serde_json::to_string(&delta("a")).unwrap() + "\n";
    io.peer.write_all(&line.as_bytes()[..5]).await.unwrap();
    assert!(timeout(Duration::from_millis(1), a.recv()).await.is_err());
    io.peer.write_all(&line.as_bytes()[5..]).await.unwrap();
    assert_eq!(next(&mut a).await, delta("a"));

    let mut large = start("b", 2);
    large["params"]["input"] = json!("x".repeat(32768));
    let sending = b.send(large);
    tokio::pin!(sending);
    assert!(
        timeout(Duration::from_millis(1), &mut sending)
            .await
            .is_err()
    );
    io.write(delta("a")).await;
    assert_eq!(next(&mut a).await, delta("a"));
    io.router.shutdown();
    assert!(sending.await.is_err());
    assert!(a.recv().await.is_err());
}

#[tokio::test]
async fn malformed_and_unsolicited_frames_fail_closed() {
    for frame in [
        json!({"id":1,"result":{}}),
        json!({"id":1,"method":"item/tool/call","result":{}}),
        json!({"method":"item/agentMessage/delta","params":{"delta":"private"}}),
    ] {
        let mut io = Fixture::new();
        let mut a = io.active("a", 1).await;
        io.write(frame).await;
        let error = a.recv().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(!error.to_string().contains("private"));
        assert!(!io.router.alive());
    }
}

#[tokio::test(start_paused = true)]
async fn a_withdrawal_wins_while_an_answer_is_queued_behind_a_blocked_write() {
    let mut io = Fixture::new();
    let mut a = io.active("a", 1).await;
    let mut b = io.bound("b");
    let mut c = io.active("c", 3).await;
    io.write(callback("a")).await;
    assert_eq!(next(&mut a).await, callback("a"));
    let mut large = start("b", 2);
    large["params"]["input"] = json!("x".repeat(32768));
    let mut blocked = Box::pin(b.send(large));
    let mut answer = Box::pin(a.send(json!({"id":7,"result":{"success":true}})));
    let tick = Duration::from_millis(1);
    assert!(timeout(tick, &mut blocked).await.is_err());
    assert!(timeout(tick, &mut answer).await.is_err());
    io.write(json!({"method":"serverRequest/resolved","params":{"threadId":"a","requestId":7}}))
        .await;
    io.write(delta("c")).await;
    assert_eq!(next(&mut c).await, delta("c"));
    assert_eq!(io.read().await["id"], 2);
    blocked.await.unwrap();
    assert!(answer.await.is_err());
    assert!(timeout(tick, io.read()).await.is_err());
}

#[tokio::test]
async fn conflicting_server_requests_cannot_claim_another_answer() {
    for conflict in [
        callback("b"),
        json!({"method":"serverRequest/resolved","params":{"threadId":"unknown","requestId":7}}),
    ] {
        let mut io = Fixture::new();
        let mut a = io.active("a", 1).await;
        let mut b = io.active("b", 2).await;
        io.write(callback("a")).await;
        assert_eq!(next(&mut a).await, callback("a"));
        io.write(conflict).await;
        assert_eq!(b.recv().await.unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(
            a.send(json!({"id":7,"result":{"success":true}}))
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn changed_account_id_invalidates_all_readers_before_dispatch() {
    let mut io = Fixture::new();
    let mut a = io.router.route().unwrap();
    let mut b = io.router.route().unwrap();
    for (id, user) in [(3, "first"), (67, "second")] {
        io.submit(&mut a, json!({"id":id,"method":"account/read"}))
            .await;
        io.write(json!({"id":id,"result":{"account":{"type":"chatgpt"},
            "requiresOpenaiAuth":true,"userId":user}}))
            .await;
        if id == 3 {
            assert_eq!(next(&mut a).await["id"], id);
        }
    }
    let lost = json!({"method":"account/updated","params":{"authMode":null}});
    assert_eq!(next(&mut b).await, lost);
    assert_eq!(next(&mut a).await, lost);
    assert!(!io.router.alive());
}

#[tokio::test]
async fn byte_limits_apply_to_individual_lines_and_each_inbox() {
    let mut io = Fixture::new();
    let mut a = io.active("a", 1).await;
    let mut b = io.active("b", 2).await;
    for _ in 0..3 {
        let mut frame = delta("a");
        frame["params"]["delta"] = json!("x".repeat(1_500_000));
        io.write(frame).await;
    }
    io.write(delta("b")).await;
    assert_eq!(next(&mut b).await, delta("b"));
    assert!(a.recv().await.is_err());
    assert_eq!(io.read().await["method"], "turn/interrupt");
    io.peer
        .write_all(&vec![b'x'; 2 * 1024 * 1024])
        .await
        .unwrap();
    assert_eq!(b.recv().await.unwrap_err().kind(), ErrorKind::InvalidData);
    assert!(!io.router.alive());
}

#[tokio::test]
async fn eof_preserves_accepted_output_and_rejects_truncated_data() {
    let mut io = Fixture::new();
    let mut a = io.active("a", 1).await;
    io.write(delta("a")).await;
    io.peer.write_all(b"{\"partial\":").await.unwrap();
    io.peer.shutdown().await.unwrap();
    assert_eq!(next(&mut a).await, delta("a"));
    assert_eq!(a.recv().await.unwrap_err().kind(), ErrorKind::UnexpectedEof);
    assert!(!io.router.alive());
}

#[tokio::test]
async fn a_burst_of_small_deltas_survives_a_busy_transcript_writer() {
    let mut io = Fixture::new();
    let mut a = io.active("a", 1).await;
    let mut b = io.active("b", 2).await;
    let frame = delta("a");
    for _ in 0..320 {
        io.write(frame.clone()).await;
    }
    io.write(done("a")).await;
    // Drain the other route before the first recipient reads any text.
    // This places the whole first burst into the inbox under test.
    io.write(delta("b")).await;
    assert_eq!(next(&mut b).await, delta("b"));
    for _ in 0..320 {
        assert_eq!(next(&mut a).await, frame);
    }
    assert_eq!(next(&mut a).await, done("a"));
    a.binding().finish();
    let mut next_a = io.bound("a");
    io.submit(&mut next_a, start("a", 3)).await;
    io.write(ack(3)).await;
    assert_eq!(next(&mut next_a).await, ack(3));
}
