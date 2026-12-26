//! The client loses its HTTP replies and both device processes restart.
//! Only the public API is used to observe committed work and recover receipts.
use super::*;
use futures_util::TryStreamExt;
use tokio::{
    io::{AsyncBufRead, Lines},
    net::TcpStream,
};
use tokio_util::io::StreamReader;

// Keep the socket open through an independently observed owner commit. Drop
// it without ever reading a response, even if the server already wrote one.
async fn send_unread(device: &Device, method: &str, input: &Value) -> TcpStream {
    let url = Url::parse(&device.base).unwrap();
    let address = url.socket_addrs(|| None).unwrap()[0];
    assert!(address.ip().is_loopback());
    let mut socket = TcpStream::connect(address).await.unwrap();
    let body = input.to_string();
    let headers = format!(
        "POST /v1/{method} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        device.token,
        body.len()
    );
    socket.write_all(headers.as_bytes()).await.unwrap();
    socket.write_all(body.as_bytes()).await.unwrap();
    socket
}

async fn events(device: &Device) -> Lines<impl AsyncBufRead + Unpin + use<>> {
    let stream = device
        .client
        .get(format!("{}/v1/events", device.base))
        .bearer_auth(&device.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes_stream()
        .map_err(std::io::Error::other);
    StreamReader::new(stream).lines()
}

async fn hint(lines: &mut Lines<impl AsyncBufRead + Unpin>, expected: &str) {
    loop {
        let line = lines
            .next_line()
            .await
            .unwrap()
            .expect("event stream ended");
        let Some(name) = line.strip_prefix("event:") else {
            continue;
        };
        assert_eq!(name.trim(), expected);
        let data = lines.next_line().await.unwrap().unwrap();
        assert_eq!(data.strip_prefix("data:").unwrap().trim(), "{}");
        return;
    }
}

// Read exactly once per SSE hint. A disconnected client must refresh on
// ready even if there is no subsequent change. No polling or event replay.
async fn refresh(
    device: &Device,
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    turn: &Value,
    desired: &str,
    first_event: &str,
) -> Value {
    timeout(LIMIT, async {
        let mut event = first_event;
        let query = json!({"threadId":turn["threadId"]});
        loop {
            hint(lines, event).await;
            event = "changed";
            let (status, view) = device.request(&device.token, "thread.read", &query).await;
            if status == StatusCode::NOT_FOUND {
                continue;
            }
            assert_eq!(status, StatusCode::OK);
            assert_eq!(view["pending"], json!([]));
            assert!(view["thread"]["path"].is_null());
            if view["thread"]["turnId"] == turn["turnId"] && view["thread"]["status"] == desired {
                return view;
            }
        }
    })
    .await
    .expect("no refresh for replicated progress")
}

#[tokio::test]
async fn lost_http_replies_survive_restart_without_answering_the_next_action() {
    let root = tempdir().unwrap();
    let (host, controller, project) = pair(root.path()).await;
    let mut stream = events(&controller).await;
    hint(&mut stream, "ready").await;
    let start = json!({
        "requestId":"start", "ownerId":host.id, "projectId":project,
        "agent":"fake", "prompt":"ask", "access":"edit"
    });
    let unread = send_unread(&controller, START, &start).await;
    let list = host
        .until("thread.list", json!({}), |list| {
            list["threads"][0]["status"] == "waiting"
        })
        .await;
    drop(unread);
    let thread = &list["threads"][0];
    let id = &thread["threadId"];
    let query = json!({"threadId":id});
    let first = json!({"threadId":id, "turnId":thread["turnId"]});
    refresh(&controller, &mut stream, &first, "waiting", "changed").await;
    let live = json!({"ownerId":host.id,"threadId":id});
    let pending = controller.ok(LIST, live.clone()).await;
    let answer = json!({
        "ownerId":host.id, "requestId":"decide", "threadId":id, "turnId":first["turnId"],
        "approvalId":pending["pending"][0]["approvalId"], "decision":"allowOnce"
    });
    let unread = send_unread(&controller, ANSWER, &answer).await;
    host.until("thread.read", query.clone(), |state| {
        state["thread"]["status"] == "completed"
    })
    .await;
    drop(unread);
    drop(stream);
    controller.stop().await;
    host.stop().await;

    // The execution owner advances to a different action while the
    // controller is disconnected. Both previous replies remain unknown.
    let host = Device::start(root.path(), "host").await;
    let next = host
        .ok(
            "turn.start",
            json!({"requestId":"next", "threadId":id, "prompt":"ask"}),
        )
        .await;
    let waiting = host
        .until("thread.read", query.clone(), |state| {
            state["pending"][0]["turnId"] == next["turnId"]
        })
        .await;
    let controller = Device::start(root.path(), "controller").await;
    let mut stream = events(&controller).await;
    let refreshed = refresh(&controller, &mut stream, &next, "waiting", "ready").await;
    assert_eq!(refreshed["turns"], waiting["turns"]);
    assert_eq!(controller.ok(START, start).await, first);
    assert_eq!(
        controller.ok(ANSWER, answer.clone()).await,
        json!({"ok":true})
    );
    let mut different = answer.clone();
    different["decision"] = json!("deny");
    rejected(
        &controller,
        ANSWER,
        &different,
        StatusCode::CONFLICT,
        "request_conflict",
    )
    .await;
    let current = controller.ok(LIST, live.clone()).await;
    assert_eq!(current["pending"], waiting["pending"]);
    let action = &current["pending"][0]["approvalId"];
    assert_ne!(action, &answer["approvalId"]);

    let stop =
        json!({"ownerId":host.id, "requestId":"cancel", "threadId":id, "turnId":next["turnId"]});
    controller.ok(STOP, stop).await;
    let cancelled = refresh(&controller, &mut stream, &next, "cancelled", "changed").await;
    let late = json!({
        "ownerId":host.id, "requestId":"late", "threadId":id, "turnId":next["turnId"],
        "approvalId":action, "decision":"allowOnce"
    });
    rejected(
        &controller,
        ANSWER,
        &late,
        StatusCode::CONFLICT,
        "stale_approval",
    )
    .await;
    assert_eq!(controller.ok(LIST, live).await["pending"], json!([]));
    let final_state = host.ok("thread.read", query).await;
    assert_eq!(cancelled["turns"], final_state["turns"]);
    assert_eq!(cancelled["entries"], final_state["entries"]);
    assert_eq!(cancelled["turns"].as_array().unwrap().len(), 2);
    let tools: Vec<_> = cancelled["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == "tool")
        .collect();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["turnId"], first["turnId"]);
    assert_eq!(tools[0]["output"], "approved");
    assert_eq!(
        host.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // A reconnect after all pages are applied must work from ready alone.
    drop(stream);
    let mut stream = events(&controller).await;
    hint(&mut stream, "ready").await;
    assert_eq!(
        controller.ok("thread.read", json!({"threadId":id})).await,
        cancelled
    );
    controller.stop().await;
    host.stop().await;
}
