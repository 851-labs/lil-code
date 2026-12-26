//! The public router served directly, without a CLI or a provider.
#![forbid(unsafe_code)]

use miso_protocol::{Devices, Failure, Hello, Issued};
use miso_server::{Control, Loopback};
use reqwest::{Client, RequestBuilder, Response, StatusCode, header};
use serde_json::json;
use std::{
    net::{SocketAddr, UdpSocket},
    time::Duration,
};
use tempfile::TempDir;
use tokio::{sync::oneshot, task::JoinHandle};

struct Server {
    client: Client,
    base: String,
    owner: String,
    control: Control,
    close: oneshot::Sender<()>,
    task: JoinHandle<()>,
    root: TempDir,
}

impl Server {
    async fn start() -> Self {
        Self::open(tempfile::tempdir().unwrap(), None, false).await
    }

    async fn open(root: TempDir, peer_bind: Option<SocketAddr>, offline: bool) -> Self {
        let (router, owner, control) = miso_server::open(
            &root.path().join("profile"),
            "isolated http tests",
            Default::default(),
            peer_bind,
            offline,
        )
        .await
        .unwrap();
        let server = Loopback::bind(router, 0).await.unwrap();
        assert_eq!(server.address().ip(), std::net::Ipv4Addr::LOCALHOST);
        assert_ne!(server.address().port(), 0);
        let base = format!("http://{}/v1", server.address());
        let (close, closed) = oneshot::channel();
        let task = tokio::spawn(async move {
            server
                .serve(async {
                    let _ = closed.await;
                })
                .await
                .unwrap();
        });
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        Self {
            client,
            base,
            owner,
            control,
            close,
            task,
            root,
        }
    }

    fn post(&self, method: &str) -> RequestBuilder {
        self.client.post(format!("{}/{method}", self.base))
    }

    fn owner_post(&self, method: &str) -> RequestBuilder {
        self.post(method).bearer_auth(&self.owner)
    }

    async fn issue(&self, scope: &str) -> Issued {
        let request = self
            .owner_post("client.issue")
            .json(&json!({"requestId":scope, "scopes":[scope]}));
        send(request, StatusCode::OK).await.json().await.unwrap()
    }

    fn events(&self) -> RequestBuilder {
        self.client.get(format!("{}/events", self.base))
    }

    async fn peer_address(&self) -> SocketAddr {
        let request = self.owner_post("device.list").json(&json!({}));
        let roster: Devices = send(request, StatusCode::OK).await.json().await.unwrap();
        assert_eq!(roster.devices.len(), 1);
        assert_eq!(roster.device_id, roster.devices[0].device_id);
        roster.devices[0].address.parse().unwrap()
    }

    async fn stop(self) -> TempDir {
        self.control.shutdown().await;
        drop(self.client);
        self.close.send(()).unwrap();
        self.task.await.unwrap();
        self.root
    }
}

async fn send(request: RequestBuilder, status: StatusCode) -> Response {
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(
        !response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );
    response
}

async fn rejected(request: RequestBuilder, status: StatusCode, code: &str) {
    let response = send(request, status).await;
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    let failure: Failure = response.json().await.unwrap();
    assert_eq!(failure.error.code, code);
    assert!(!failure.error.message.is_empty());
    assert!(!failure.error.message.contains("private-marker"));
}

#[tokio::test]
async fn dropping_router_releases_port_and_offline_retains_bound_address() {
    let bind = SocketAddr::from(([127, 0, 0, 1], 0));
    let server = Server::open(tempfile::tempdir().unwrap(), Some(bind), false).await;
    let address = server.peer_address().await;
    assert_eq!(address.ip(), bind.ip());
    assert_ne!(address.port(), 0);
    assert_eq!(
        UdpSocket::bind(address).unwrap_err().kind(),
        std::io::ErrorKind::AddrInUse
    );

    // End HTTP serving without calling Control::shutdown. The router alone
    // owns the running profile, even while its control handle is still live.
    drop(server.client);
    server.close.send(()).unwrap();
    server.task.await.unwrap();
    let guard = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(socket) = UdpSocket::bind(address) {
                break socket;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();

    let offline = Server::open(server.root, None, true).await;
    assert_eq!(offline.peer_address().await, address);
    rejected(
        offline
            .owner_post("device.invite")
            .json(&json!({"requestId":"offline"})),
        StatusCode::CONFLICT,
        "offline",
    )
    .await;
    let root = offline.stop().await;
    drop(guard);

    let again = Server::open(root, Some(bind), false).await;
    assert_eq!(again.peer_address().await, address);
    assert_eq!(
        UdpSocket::bind(address).unwrap_err().kind(),
        std::io::ErrorKind::AddrInUse
    );
    again.stop().await;
}

#[tokio::test]
async fn commands_and_streams_reject_missing_credentials_and_browser_origins() {
    let server = Server::start().await;
    for request in [
        server.post("server.hello").json(&json!({})),
        server.events().query(&[("after", "foreign")]),
    ] {
        let fresh = || request.try_clone().unwrap();
        rejected(fresh(), StatusCode::UNAUTHORIZED, "unauthorized").await;
        rejected(
            fresh().bearer_auth("private-marker"),
            StatusCode::UNAUTHORIZED,
            "unauthorized",
        )
        .await;
        for origin in ["null", "https://example.invalid"] {
            rejected(
                fresh()
                    .bearer_auth(&server.owner)
                    .header(header::ORIGIN, origin),
                StatusCode::FORBIDDEN,
                "forbidden",
            )
            .await;
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn invalid_event_queries_return_the_public_error_envelope() {
    let server = Server::start().await;
    rejected(
        server.events().bearer_auth(&server.owner),
        StatusCode::BAD_REQUEST,
        "invalid_params",
    )
    .await;
    for query in [
        "after",
        "after=",
        "unknown=value",
        "after=a&unknown=value",
        "after=a&%61fter=b",
        "text=true",
        "text=false",
        "text",
        "text=",
        "text=1",
        "text=True",
        "text=private-marker",
        "text=false&text=true",
        "after=a&after=b",
        "after=a&text=true",
    ] {
        rejected(
            server
                .client
                .get(format!("{}/events?{query}", server.base))
                .bearer_auth(&server.owner),
            StatusCode::BAD_REQUEST,
            "invalid_params",
        )
        .await;
    }
    server.stop().await;
}

#[tokio::test]
async fn an_idle_change_stream_opens_at_once() {
    let server = Server::start().await;
    let snapshot: serde_json::Value = server
        .owner_post("workspace.read")
        .body("{}")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut stream = server
        .client
        .get(format!(
            "{}/events?after={}",
            server.base,
            snapshot["cursor"].as_str().unwrap()
        ))
        .bearer_auth(&server.owner)
        .send()
        .await
        .unwrap();
    // Well before the first keep-alive.
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), stream.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(first.starts_with(b":"));
    drop(stream);
    server.stop().await;
}

#[tokio::test]
async fn malformed_input_and_unknown_methods_use_the_public_error_envelope() {
    let server = Server::start().await;
    for body in [
        r#"{"private-marker":"unfinished"#,
        r#"["private-marker"]"#,
        r#"{"private-marker":true}"#,
    ] {
        rejected(
            server.owner_post("server.hello").body(body),
            StatusCode::BAD_REQUEST,
            "invalid_params",
        )
        .await;
    }
    rejected(
        server.owner_post("private-marker").json(&json!({})),
        StatusCode::NOT_FOUND,
        "method_not_found",
    )
    .await;
    server.stop().await;
}

#[tokio::test]
async fn advertised_request_limit_includes_the_last_byte_of_valid_json() {
    let server = Server::start().await;
    let hello = || server.owner_post("server.hello");
    let response = send(hello().json(&json!({})), StatusCode::OK).await;
    let info: Hello = response.json().await.unwrap();
    assert_eq!(info.max_request_bytes, 1024 * 1024);

    // Both bodies are valid and decode to the same empty request.
    let mut body = b"{}".to_vec();
    body.resize(info.max_request_bytes, b' ');
    let response = send(hello().body(body.clone()), StatusCode::OK).await;
    assert_eq!(
        response.json::<Hello>().await.unwrap().device_id,
        info.device_id
    );
    body.push(b' ');
    rejected(
        hello().body(body),
        StatusCode::PAYLOAD_TOO_LARGE,
        "request_too_large",
    )
    .await;
    server.stop().await;
}

async fn subscribe(request: RequestBuilder) -> Response {
    let mut response = send(request, StatusCode::OK).await;
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let mut frame = Vec::new();
    while !frame.ends_with(b"\n\n") {
        let chunk = response
            .chunk()
            .await
            .unwrap()
            .expect("expected opening comment");
        frame.extend_from_slice(&chunk);
    }
    assert_eq!(frame, b": open\n\n");
    response
}

#[tokio::test]
async fn reconnect_starts_with_a_comment_and_revocation_closes_the_live_stream() {
    let server = Server::start().await;
    let runner = server.issue("run").await;
    rejected(
        server
            .events()
            .query(&[("after", "foreign")])
            .bearer_auth(&runner.token),
        StatusCode::FORBIDDEN,
        "forbidden",
    )
    .await;
    rejected(
        server
            .post("workspace.read")
            .json(&json!({}))
            .bearer_auth(&runner.token),
        StatusCode::FORBIDDEN,
        "forbidden",
    )
    .await;
    let grant = server.issue("read").await;
    let snapshot = || {
        server
            .post("workspace.read")
            .json(&json!({}))
            .bearer_auth(&grant.token)
    };
    let events = |view: &serde_json::Value| {
        server
            .events()
            .query(&[("after", view["cursor"].as_str().unwrap())])
            .bearer_auth(&grant.token)
    };
    let first = send(snapshot(), StatusCode::OK).await.json().await.unwrap();
    drop(subscribe(events(&first)).await);

    // The explicit cursor takes precedence over a stale Last-Event-ID.
    let change = server
        .owner_post("section.create")
        .json(&json!({"requestId":"change","name":"Work"}));
    send(change, StatusCode::OK).await;
    let latest: serde_json::Value = send(snapshot(), StatusCode::OK).await.json().await.unwrap();
    assert_ne!(first["cursor"], latest["cursor"]);
    let stream = subscribe(events(&latest).header("last-event-id", "outdated")).await;
    let revoke = server
        .owner_post("client.revoke")
        .json(&json!({"requestId":"revoke","clientId":grant.client_id}));
    send(revoke, StatusCode::OK).await;
    assert!(stream.bytes().await.unwrap().is_empty());
    rejected(events(&latest), StatusCode::UNAUTHORIZED, "unauthorized").await;
    server.stop().await;
}
