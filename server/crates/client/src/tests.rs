use super::*;
use lil_code_protocol::{
    Empty, StartTurn,
    methods::{SERVER_HELLO, TURN_START},
};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

const TOKEN: &str = "synthetic-client-marker";

async fn request(socket: &mut TcpStream) -> (String, Vec<u8>) {
    let mut stream = BufReader::new(socket);
    let mut head = String::new();
    let mut size = 0;
    loop {
        let mut line = String::new();
        assert!(stream.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
            size = n.trim().parse::<usize>().unwrap();
        }
        head.push_str(&line);
    }
    assert!(
        head.to_lowercase()
            .contains(&format!("authorization: bearer {TOKEN}\r\n"))
    );
    let mut body = vec![0; size];
    stream.read_exact(&mut body).await.unwrap();
    (head, body)
}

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
    let (client, server) = peer("200 OK", "", r#"{"threadId":"t","turnId":"second"}"#).await;
    let input = StartTurn {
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
        "event: ready\r\ndata: {}\r\n\r\n",
        "event: future\ndata: {}\n\n",
        "event: changed\ndata: {\ndata: \"projectId\":\"π\"}\n\n",
        "event: changed\ndata: {}\n\n",
        "event: changed\ndata: {\"projectId\":\"unfinished\"}",
    );
    let (client, server) = peer(
        "200 OK",
        "Content-Type: text/event-stream; charset=utf-8\r\n",
        frames,
    )
    .await;
    let mut stream = client.events().await.unwrap();
    assert!(matches!(stream.next().await.unwrap(), Some(Event::Ready)));
    assert!(
        matches!(stream.next().await.unwrap(), Some(Event::Changed(r)) if r.project_id.as_deref() == Some("π"))
    );
    assert!(
        matches!(stream.next().await.unwrap(), Some(Event::Changed(r)) if r.project_id.is_none())
    );
    assert!(stream.next().await.unwrap().is_none());
    assert!(server.await.unwrap().0.starts_with("GET /v1/events HTTP/"));
}

#[tokio::test]
async fn events_reject_non_streams_incomplete_json_and_unbounded_frames() {
    let (client, server) = peer("200 OK", "Content-Type: text/html\r\n", "not an event").await;
    assert!(matches!(
        client.events().await,
        Err(Error::InvalidResponse(200))
    ));
    server.await.unwrap();
    let event_headers = "Content-Type: text/event-stream\r\n";
    let (client, server) = peer("200 OK", event_headers, "event: changed\ndata: {\n\n").await;
    assert!(matches!(
        client.events().await.unwrap().next().await,
        Err(Error::InvalidEvent)
    ));
    server.await.unwrap();
    let (client, server) = peer("200 OK", event_headers, &"x".repeat(20_000)).await;
    assert!(matches!(
        client.events().await.unwrap().next().await,
        Err(Error::ResponseTooLarge(_))
    ));
    server.await.unwrap();
}
