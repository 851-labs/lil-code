//! The public router served directly, without a CLI or a provider.
#![forbid(unsafe_code)]

use lil_code_protocol::{Failure, Hello, Issued};
use lil_code_server::{Control, Loopback};
use reqwest::{Client, RequestBuilder, Response, StatusCode, header};
use serde_json::json;
use std::time::Duration;
use tokio::{sync::oneshot, task::JoinHandle};

struct Server {
    client: Client,
    base: String,
    owner: String,
    control: Control,
    close: oneshot::Sender<()>,
    task: JoinHandle<()>,
    _root: tempfile::TempDir,
}

impl Server {
    async fn start() -> Self {
        let root = tempfile::tempdir().unwrap();
        let (router, owner, control) = lil_code_server::open(
            &root.path().join("profile"),
            "isolated http tests",
            Default::default(),
            None,
            false,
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
            _root: root,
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

    async fn stop(self) {
        self.control.shutdown().await;
        drop(self.client);
        self.close.send(()).unwrap();
        self.task.await.unwrap();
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
async fn commands_and_streams_reject_missing_credentials_and_browser_origins() {
    let server = Server::start().await;
    for request in [
        server.post("server.hello").json(&json!({})),
        server.events(),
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
            .expect("expected ready event");
        frame.extend_from_slice(&chunk);
    }
    assert_eq!(frame, b"event: ready\ndata: {}\n\n");
    response
}

#[tokio::test]
async fn reconnect_starts_with_ready_and_revocation_closes_the_live_stream() {
    let server = Server::start().await;
    let runner = server.issue("run").await;
    rejected(
        server.events().bearer_auth(&runner.token),
        StatusCode::FORBIDDEN,
        "forbidden",
    )
    .await;

    let grant = server.issue("read").await;
    let events = || server.events().bearer_auth(&grant.token);
    drop(subscribe(events()).await);

    // A disconnected client refreshes on ready. No previous change is replayed.
    let change = server
        .owner_post("preferences.set")
        .json(&json!({"requestId":"change","key":"theme","value":"dark"}));
    send(change, StatusCode::OK).await;
    let stream = subscribe(events().header("last-event-id", "outdated")).await;
    let revoke = server
        .owner_post("client.revoke")
        .json(&json!({"requestId":"revoke","clientId":grant.client_id}));
    send(revoke, StatusCode::OK).await;
    assert!(stream.bytes().await.unwrap().is_empty());
    rejected(events(), StatusCode::UNAUTHORIZED, "unauthorized").await;
    server.stop().await;
}
