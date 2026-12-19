//! Probe a caller-supplied foreground endpoint without a service manager.
use axum::{
    Json, Router,
    http::{StatusCode, Uri},
};
use lil_code_protocol::methods::{CLIENT_CURRENT, THREAD_LIST, THREAD_READ};
use serde_json::{Value, json};
use std::{
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, net::TcpListener, process::Command, time::timeout};

const TOKEN: &str = "synthetic-private-bearer";
const DETAIL: &str = "private-upstream-detail";

// No body means the peer accepts the request but never responds.
type Step = (&'static str, StatusCode, Option<Value>);

fn hello(version: u8) -> Step {
    (
        "/v1/server.hello",
        StatusCode::OK,
        Some(json!({
            "version": version, "deviceId": "fixture", "capabilities": [], "maxRequestBytes": 4096
        })),
    )
}

async fn refused(action: &str, steps: Vec<Step>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let expected: Vec<_> = steps.iter().map(|s| s.0).collect();
    let paths = Arc::new(Mutex::new(Vec::new()));
    let seen = paths.clone();
    let app = Router::new().fallback(move |uri: Uri| {
        let mut calls = seen.lock().unwrap();
        let step = steps.get(calls.len()).cloned();
        calls.push(uri.path().to_owned());
        async move {
            match step {
                Some((_, status, Some(body))) => (status, Json(body)),
                Some((_, _, None)) => std::future::pending().await,
                None => (StatusCode::NOT_FOUND, Json(Value::Null)),
            }
        }
    });
    let stub = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let home = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_lil-code"))
        .args(["service", action, "--external"])
        .env_clear()
        .env("HOME", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .current_dir(home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let input = json!({"url": url, "token": TOKEN, "deviceId": "fixture"});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{input}\n").as_bytes())
        .await
        .unwrap();
    let output = timeout(Duration::from_secs(10), child.wait_with_output())
        .await
        .expect("CLI exceeded its probe deadline")
        .unwrap();
    stub.abort();
    assert_eq!(*paths.lock().unwrap(), expected);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(!message.contains(TOKEN) && !message.contains(DETAIL));
    message
}

#[tokio::test]
async fn incompatible_major_stops_before_reading_the_catalog() {
    for action in ["discover", "ensure"] {
        let message = refused(action, vec![hello(2)]).await;
        assert!(message.contains("Incompatible HTTP API version"));
    }
}

#[tokio::test]
async fn ensure_requires_both_thread_methods() {
    for only in [THREAD_LIST.info(), THREAD_READ.info()] {
        let list = (
            "/v1/api.list",
            StatusCode::OK,
            Some(json!({"methods": [only]})),
        );
        let message = refused("ensure", vec![hello(1), list]).await;
        assert!(message.contains("Missing required thread methods"));
    }
}

#[tokio::test]
async fn a_catalog_cannot_confer_read_permission_on_a_run_only_client() {
    let methods = [
        THREAD_LIST.info(),
        THREAD_READ.info(),
        CLIENT_CURRENT.info(),
    ];
    let list = (
        "/v1/api.list",
        StatusCode::OK,
        Some(json!({"methods":methods})),
    );
    let grant = (
        "/v1/client.current",
        StatusCode::OK,
        Some(json!({"clientId":"runner","scopes":["run"],"projectId":"fixture"})),
    );
    let message = refused("ensure", vec![hello(1), list, grant]).await;
    assert!(message.contains("Session lacks thread read access"));
}

#[tokio::test]
async fn a_stalled_catalog_times_out_without_retrying_discovery() {
    let stalled = ("/v1/api.list", StatusCode::OK, None);
    let start = Instant::now();
    let message = refused("ensure", vec![hello(1), stalled]).await;
    // Both three-second deadlines can expire together. An immediate transport
    // failure would not exercise either timeout.
    assert!(start.elapsed() >= Duration::from_secs(2));
    assert!(message.contains("Server probe timed out") || message.contains("Server probe failed"));
}

#[tokio::test]
async fn untrusted_error_messages_and_reflected_bearers_stay_private() {
    for (detail, expected) in [
        (DETAIL, "Server authentication failed"),
        (TOKEN, "Server probe failed"),
    ] {
        let body = json!({"error": {"code": "forbidden", "message": detail}});
        let rejection = ("/v1/server.hello", StatusCode::FORBIDDEN, Some(body));
        let message = refused("discover", vec![rejection]).await;
        assert!(message.contains(expected));
    }
}
