//! Exercise the public client against a one-request loopback peer.
#![forbid(unsafe_code)]

mod support;

use miso_client::{Change, ChangeBatch, Client, Error};
use miso_protocol::{
    Empty, StartTurn, TextDelta,
    methods::{SERVER_HELLO, TURN_START},
};
use serde_json::{Value, json};
use std::time::Duration;
use support::{TOKEN, request};
use tokio::{io::AsyncWriteExt, net::TcpListener, task::JoinHandle};

async fn peer(status: &str, headers: &str, body: &str) -> (Client, JoinHandle<(String, Vec<u8>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let client = Client::new(&url, TOKEN.into()).unwrap();
    let response = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let received = request(&mut socket).await;
        socket.write_all(response.as_bytes()).await.unwrap();
        received
    });
    (client, task)
}

#[test]
fn destination_must_be_a_numeric_loopback_socket() {
    for url in [
        "https://127.0.0.1:1",
        "http://localhost:80",
        "http://127.0.0.1:0",
        "http://0.0.0.0:1",
        "http://[::]:1",
        "http://192.0.2.1:80",
        "http://127.0.0.1:1234@192.0.2.1:1234",
        "http://127.0.0.1:1234/unexpected",
    ] {
        assert!(matches!(
            Client::new(url, TOKEN.into()),
            Err(Error::InvalidEndpoint)
        ));
    }
    assert!(Client::new("http://[::1]:8080/", TOKEN.into()).is_ok());
    assert!(Client::new("http://127.0.0.1:8080", "invalid\n".into()).is_err());
}

#[tokio::test]
async fn typed_request_ties_input_and_result_to_the_wire_name() {
    let (client, server) = peer(
        "200 OK",
        "",
        r#"{"cursor":"a","type":"text","ownerId":"o","threadId":"t","turnId":"second"}"#,
    )
    .await;
    let input = StartTurn {
        access: Some(miso_protocol::Access::None),
        expected_head_turn_id: Some("first".into()),
        thread_id: "t".into(),
        request_id: "stable".into(),
        prompt: "continue".into(),
        attachment_ids: vec![],
    };
    let receipt = client.request(TURN_START, &input).await.unwrap();
    assert_eq!(receipt.turn_id, "second");
    let (head, body) = server.await.unwrap();
    assert!(head.starts_with("POST /v1/turn.start HTTP/"));
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["access"],
        "none"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        serde_json::to_value(&input).unwrap()
    );
}

#[tokio::test]
async fn no_path_traversal_redirect_or_reflected_credentials() {
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let location = format!(
        "Location: http://{}/other\r\n",
        target.local_addr().unwrap()
    );
    let (client, server) = peer("307 Temporary Redirect", &location, TOKEN).await;
    for name in ["../other", ".", "", "thread.start?token", "api..list"] {
        assert!(matches!(
            client.call(name, &json!({})).await,
            Err(Error::InvalidMethod)
        ));
    }
    let error = tokio::time::timeout(Duration::from_secs(3), client.call("api.list", &json!({})))
        .await
        .unwrap()
        .unwrap_err();
    assert!(matches!(error, Error::InvalidResponse(307)));
    assert!(!format!("{error:?} {error}").contains(TOKEN));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), target.accept())
            .await
            .is_err()
    );
    server.await.unwrap();
    let body = json!({"error":{"code":"bad_input","message":TOKEN}}).to_string();
    let (client, server) = peer("400 Bad Request", "", &body).await;
    assert!(!client.is_displayable_id(TOKEN));
    assert!(!client.is_displayable_id("option;command"));
    assert!(client.is_displayable_id("t_01-a"));
    assert!(matches!(
        client.request(SERVER_HELLO, &Empty {}).await,
        Err(Error::InvalidResponse(400))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn distinguish_declared_errors_size_limits_and_malformed_replies() {
    let body = r#"{"error":{"code":"busy","message":"Try later"}}"#;
    let (client, server) = peer("409 Conflict", "", body).await;
    assert!(
        matches!(client.call("turn.start",&json!({})).await, Err(Error::Rejected{status:409,code,..}) if code=="busy")
    );
    server.await.unwrap();
    let (client, server) = peer("200 OK", "", "{  }").await;
    assert!(matches!(
        client
            .with_limits(Duration::from_secs(3), 3)
            .call("api.list", &json!({}))
            .await,
        Err(Error::ResponseTooLarge(3))
    ));
    server.await.unwrap();
    let (client, server) = peer("200 OK", "", TOKEN).await;
    let error = client.call("api.list", &json!({})).await.unwrap_err();
    assert!(matches!(error, Error::InvalidResponse(200)));
    assert!(!format!("{error:?} {error}").contains(TOKEN));
    server.await.unwrap();
}

#[tokio::test]
async fn events_handle_comments_multiple_frames_and_eof() {
    let frames = concat!(
        ": heartbeat\n\n",
        "event: removed\r\ndata: {\r\ndata: \"cursor\":\"a\",\"type\":\"removed\",\"kind\":\"project\",\"id\":\"π\",\"future\":[1]}\r\nid: a\r\n\r\n",
        "event: reset\ndata: {\"type\":\"reset\"}\n\n",
        "event: removed\ndata: {\"id\":\"unfinished\"}",
    );
    let (client, server) = peer(
        "200 OK",
        "Content-Type: text/event-stream; charset=utf-8\r\n",
        frames,
    )
    .await;
    let mut stream = client.events_after("a&b").await.unwrap();
    let Some(ChangeBatch::Saved { cursor, changes }) = stream.next().await.unwrap() else {
        panic!("expected removal");
    };
    assert_eq!(cursor, "a");
    assert!(matches!(changes.as_slice(), [Change::Removed { id, .. }] if id == "π"));
    assert!(matches!(
        stream.next().await.unwrap(),
        Some(ChangeBatch::Reset)
    ));
    assert!(stream.next().await.unwrap().is_none());
    assert!(
        server
            .await
            .unwrap()
            .0
            .starts_with("GET /v1/events?after=a%26b HTTP/")
    );
}

#[tokio::test]
async fn live_text_decodes_across_http_chunks_inside_a_character() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let client = Client::new(&url, TOKEN.into()).unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (head, _) = request(&mut socket).await;
        assert!(head.starts_with("GET /v1/events?after=start HTTP/"));
        let headers = concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/event-stream\r\n",
            "Transfer-Encoding: chunked\r\n\r\n",
        );
        socket.write_all(headers.as_bytes()).await.unwrap();
        let frames = concat!(
            ": open\n\n",
            "event: text\ndata: ",
            r#"{"cursor":"a","type":"text","ownerId":"o","threadId":"t","turnId":"u","entryId":"i","position":4,"offset":2,"text":"🙂\n","extra":true}"#,
            "\nid: a\n\nevent: reset\ndata: {\"type\":\"reset\"}\n\n",
        );
        let (first, second) = frames.as_bytes().split_at(frames.find('🙂').unwrap() + 1);
        for chunk in [first, second] {
            let size = format!("{:x}\r\n", chunk.len());
            socket.write_all(size.as_bytes()).await.unwrap();
            socket.write_all(chunk).await.unwrap();
            socket.write_all(b"\r\n").await.unwrap();
        }
        socket.write_all(b"0\r\n\r\n").await.unwrap();
    });
    let mut stream = client.events_after("start").await.unwrap();
    let Some(ChangeBatch::Saved { changes, .. }) = stream.next().await.unwrap() else {
        panic!("expected a complete group");
    };
    let [Change::Text { delta, .. }] = changes.as_slice() else {
        panic!("expected text");
    };
    assert_eq!(
        *delta,
        TextDelta {
            thread_id: "t".into(),
            turn_id: "u".into(),
            entry_id: "i".into(),
            position: 4,
            offset: 2,
            text: "🙂\n".into(),
        }
    );
    assert!(matches!(
        stream.next().await.unwrap(),
        Some(ChangeBatch::Reset)
    ));
    assert!(stream.next().await.unwrap().is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn live_text_limit_counts_the_entire_event() {
    const LIMIT: usize = 16 * 1024;
    let prefix = concat!(
        "event: text\ndata: ",
        r#"{"cursor":"a","type":"text","ownerId":"o","threadId":"t","turnId":"u","entryId":"i","position":1,"offset":0,"text":""#,
    );
    let suffix = "\"}\nid: a\n\n";
    let text = "a".repeat(LIMIT - prefix.len() - suffix.len());
    let frames = format!("{prefix}{text}{suffix}{prefix}{text}b{suffix}");
    let (client, server) = peer("200 OK", "Content-Type: text/event-stream\r\n", &frames).await;
    let mut stream = client.events_after("start").await.unwrap();
    let Some(ChangeBatch::Saved { changes, .. }) = stream.next().await.unwrap() else {
        panic!("expected text at the limit");
    };
    assert!(matches!(changes.as_slice(), [Change::Text { delta, .. }] if delta.text == text));
    assert!(matches!(
        stream.next().await,
        Err(Error::ResponseTooLarge(LIMIT))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn events_reject_non_streams_incomplete_json_and_unbounded_frames() {
    let (client, server) = peer("200 OK", "Content-Type: text/html\r\n", "not an event").await;
    assert!(matches!(
        client.events_after("start").await,
        Err(Error::InvalidResponse(200))
    ));
    server.await.unwrap();
    let event_headers = "Content-Type: text/event-stream\r\n";
    let (client, server) = peer("200 OK", event_headers, "event: thread\ndata: {\n\n").await;
    assert!(matches!(
        client.events_after("start").await.unwrap().next().await,
        Err(Error::InvalidEvent)
    ));
    server.await.unwrap();
    let (client, server) = peer("200 OK", event_headers, "event: text\ndata: {}\n\n").await;
    assert!(matches!(
        client.events_after("start").await.unwrap().next().await,
        Err(Error::InvalidEvent)
    ));
    server.await.unwrap();
    let (client, server) = peer(
        "200 OK",
        event_headers,
        &"x".repeat(miso_protocol::MAX_CHANGE_BYTES + 1025),
    )
    .await;
    assert!(matches!(
        client.events_after("start").await.unwrap().next().await,
        Err(Error::ResponseTooLarge(_))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn json_requests_preserve_new_fields_from_a_newer_server() {
    let reply = json!({
        "version": 1, "deviceId": "test", "capabilities": [],
        "maxRequestBytes": 4096, "extra": {"limit": 12}
    });
    let (client, server) = peer("200 OK", "", &reply.to_string()).await;
    let value = client.request_json(SERVER_HELLO, &Empty {}).await.unwrap();
    assert_eq!(value, reply);
    let (head, body) = server.await.unwrap();
    assert!(head.starts_with("POST /v1/server.hello HTTP/"));
    assert_eq!(body, b"{}");
}

#[tokio::test]
async fn raw_event_relay_preserves_comments_and_partial_frames() {
    let frames = ": ping\r\n\r\nevent: reset\ndata: {\"type\":\"reset\"}\n\nevent: thread\ndata: {";
    let (client, server) = peer("200 OK", "Content-Type: text/event-stream\r\n", frames).await;
    let mut stream = client.change_bytes("start").await.unwrap();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next_chunk().await.unwrap() {
        bytes.extend_from_slice(&chunk);
    }
    assert_eq!(bytes, frames.as_bytes());
    server.await.unwrap();
}

#[tokio::test]
async fn stream_rejections_report_safe_errors_and_hide_unsafe_diagnostics() {
    let body = r#"{"error":{"code":"forbidden","message":"Read access required"}}"#;
    let (client, server) = peer("403 Forbidden", "", body).await;
    assert!(matches!(
        client.events_after("start").await,
        Err(Error::Rejected { status: 403, code, message })
            if code == "forbidden" && message == "Read access required"
    ));
    server.await.unwrap();
    for (code, message) in [
        (TOKEN, "Denied"),
        ("forbidden", TOKEN),
        ("forbidden", "\x1b[2J"),
    ] {
        let body = json!({"error": {"code": code, "message": message}});
        let (client, server) = peer("403 Forbidden", "", &body.to_string()).await;
        assert!(matches!(
            client.events_after("start").await,
            Err(Error::InvalidResponse(403))
        ));
        server.await.unwrap();
    }
}

#[tokio::test]
async fn ignoring_additions_preserves_duplicate_field_and_trailing_data_checks() {
    use miso_protocol::methods::CLIENT_CURRENT;
    for body in [
        r#"{"clientId":"c","extra":0,"scopes":["read"],"sco\u0070es":["admin"]}"#,
        r#"{"clientId":"c","scopes":["read"],"extra":1} {}"#,
    ] {
        let (client, server) = peer("200 OK", "", body).await;
        assert!(matches!(
            client.request(CLIENT_CURRENT, &Empty {}).await,
            Err(Error::InvalidResponse(200))
        ));
        server.await.unwrap();
    }
}

#[tokio::test]
async fn changes_reject_unknown_or_inconsistent_frames_without_applying_a_partial_group() {
    let first = "event: removed\ndata: {\"cursor\":\"one\",\"type\":\"removed\",\"kind\":\"thread\",\"id\":\"old\"}\n\n";
    for (name, kind, cursor, id) in [
        ("future", "future", "one", "one"),
        ("entry", "removed", "one", "one"),
        ("removed", "removed", "two", "two"),
        ("removed", "removed", "one", "two"),
    ] {
        let data = json!({"cursor":cursor,"type":kind,"kind":"account","id":"gone"});
        let frames = format!("{first}event: {name}\ndata: {data}\nid: {id}\n\n");
        let (client, server) = peer("200 OK", "Content-Type: text/event-stream\r\n", &frames).await;
        let mut changes = client.events_after("start").await.unwrap();
        assert!(matches!(changes.next().await, Err(Error::InvalidEvent)));
        server.await.unwrap();
    }
}

#[tokio::test]
async fn changes_discard_partial_groups_at_eof_or_reset() {
    let first = "event: removed\ndata: {\"cursor\":\"one\",\"type\":\"removed\",\"kind\":\"thread\",\"id\":\"old\"}\n\n";
    let last = "event: removed\ndata: {\"cursor\":\"one\",\"type\":\"removed\",\"kind\":\"account\",\"id\":\"gone\"}\nid: one\n\n";
    for tail in ["", "event: reset\ndata: {\"type\":\"reset\"}\n\n", last] {
        let (client, server) = peer(
            "200 OK",
            "Content-Type: text/event-stream\r\n",
            &format!("{first}{tail}"),
        )
        .await;
        let mut changes = client.events_after("start").await.unwrap();
        match changes.next().await.unwrap() {
            Some(ChangeBatch::Reset) => assert!(tail.contains("reset")),
            Some(ChangeBatch::Saved { cursor, changes }) => {
                assert_eq!(tail, last);
                assert_eq!(cursor, "one");
                assert_eq!(changes.len(), 2);
            }
            None => assert!(tail.is_empty()),
        }
        assert!(changes.next().await.unwrap().is_none());
        assert!(
            server
                .await
                .unwrap()
                .0
                .starts_with("GET /v1/events?after=start HTTP/")
        );
    }
}
