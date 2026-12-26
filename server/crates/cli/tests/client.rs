//! Verify the public Rust client against a separate server process.

#[path = "client/changes.rs"]
mod changes;
mod support;
#[path = "client/v1.rs"]
mod v1;

use miso::protocol::{
    Empty, Register,
    methods::{PROJECT_LIST, PROJECT_REGISTER, SERVER_HELLO, WORKSPACE_READ},
};
use miso::{
    Client,
    client::{Change, ChangeBatch, Error},
};
use serde_json::{Value, json};
use std::{fs, time::Duration};
use support::Server;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(15);

#[tokio::test]
async fn typed_discovery_changes_reconnect_and_revocation() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("project");
    fs::create_dir(&folder).unwrap();
    let mut server = Server::spawn(
        Server::command(&root.path().join("profile")),
        "client fixture passphrase",
        LIMIT,
    )
    .await;
    let owner = Client::new(&server.base, server.owner.clone()).unwrap();
    assert_eq!(
        owner
            .request(SERVER_HELLO, &Empty {})
            .await
            .unwrap()
            .version,
        1
    );

    // Issue and revoke through an independent HTTP implementation.
    let grant: Value = server
        .send(
            &server.owner,
            "client.issue",
            &json!({"requestId":"grant", "scopes":["read"]}),
        )
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let reader = Client::new(&server.base, grant["token"].as_str().unwrap().to_owned()).unwrap();
    let workspace = reader.request(WORKSPACE_READ, &Empty {}).await.unwrap();
    let mut stream = reader.events_after(&workspace.cursor).await.unwrap();

    let input = Register {
        request_id: "create".into(),
        name: None,
        path: folder.to_str().unwrap().to_owned(),
        trusted: false,
    };
    let register = PROJECT_REGISTER;
    let created = owner.request(register, &input).await.unwrap();
    let repeated = owner.request(register, &input).await.unwrap();
    assert_eq!(repeated.project_id, created.project_id);
    // Cross-client recovery must preserve the original JSON, including nulls.
    let mut original = serde_json::to_value(&input).unwrap();
    let raw = owner.call(register.name(), &original).await.unwrap();
    assert_eq!(raw["projectId"], created.project_id);
    assert!(
        original
            .as_object_mut()
            .unwrap()
            .remove("name")
            .unwrap()
            .is_null()
    );
    assert!(matches!(
        owner.call(register.name(), &original).await,
        Err(Error::Rejected { status: 409, code, .. }) if code == "request_conflict"
    ));
    let Some(ChangeBatch::Saved { cursor, changes }) =
        timeout(LIMIT, stream.next()).await.unwrap().unwrap()
    else {
        panic!("missing project change");
    };
    assert!(
        matches!(changes.as_slice(), [Change::Project { project, position: 0 }] if project.project_id == created.project_id)
    );
    drop(stream);
    let mut reconnected = reader.events_after(&cursor).await.unwrap();
    let refreshed = reader.request(PROJECT_LIST, &Empty {}).await.unwrap();
    assert_eq!(refreshed.projects[0].project_id, created.project_id);
    assert!(matches!(
        reader.request(PROJECT_REGISTER, &input).await,
        Err(Error::Rejected { status: 403, .. })
    ));

    server
        .send(
            &server.owner,
            "client.revoke",
            &json!({"requestId":"revoke", "clientId":grant["clientId"]}),
        )
        .await
        .error_for_status()
        .unwrap();
    assert!(
        timeout(LIMIT, reconnected.next())
            .await
            .unwrap()
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        reader.events_after(&cursor).await,
        Err(Error::Rejected { status: 401, .. })
    ));
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn cli_follows_the_supplied_cursor_or_reads_one_with_the_same_token() {
    use axum::{
        Json, Router,
        http::{HeaderMap, Uri},
        routing::{get, post},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::{net::TcpListener, process::Command};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let reads = Arc::new(AtomicUsize::new(0));
    let count = reads.clone();
    let workspace = post(
        move |headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer client-fixture");
            assert_eq!(body, json!({}));
            count.fetch_add(1, Ordering::SeqCst);
            Json(json!({
                "cursor":"fresh.2","threads":[],"projects":[],"accounts":[],"agents":[],"sidebar":null
            }))
        },
    );
    let app = Router::new().route("/v1/workspace.read", workspace).route(
        "/v1/events",
        get(|uri: Uri, headers: HeaderMap| async move {
            assert_eq!(headers["authorization"], "Bearer client-fixture");
            (
                [("content-type", "text/event-stream")],
                format!(": {uri}\n\nevent: reset\ndata: {{\"type\":\"reset\"}}\n\n"),
            )
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for (flag, path, expected_reads) in [
        (Some("--after=cursor.1"), "/v1/events?after=cursor.1", 0),
        (None, "/v1/events?after=fresh.2", 1),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_miso"))
            .env_clear()
            .env("MISO_URL", &url)
            .env("MISO_TOKEN", "client-fixture")
            .args(["api", "events"])
            .args(flag)
            .output()
            .await
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            out.stdout,
            format!(": {path}\n\nevent: reset\ndata: {{\"type\":\"reset\"}}\n\n").as_bytes()
        );
        assert_eq!(reads.load(Ordering::SeqCst), expected_reads);
    }
    let removed = Command::new(env!("CARGO_BIN_EXE_miso"))
        .env_clear()
        .env("MISO_URL", &url)
        .env("MISO_TOKEN", "client-fixture")
        .args(["api", "events", "--text"])
        .output()
        .await
        .unwrap();
    assert!(!removed.status.success());
    assert!(String::from_utf8_lossy(&removed.stderr).contains("--text"));
    server.abort();
}

#[tokio::test]
async fn cli_passes_through_discovery_fields_from_newer_servers() {
    use axum::{Json, Router, routing::post};
    use tokio::{net::TcpListener, process::Command};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let method = json!({
        "name": "test.query",
        "summary": "Synthetic method",
        "grant": "read",
        "mutation": false,
        "newField": "preserve me"
    });
    let list = json!({"methods": [method], "extra": true});
    let detail = json!({
        "method": method,
        "inputSchema": {},
        "resultSchema": {},
        "example": {},
        "extra": true
    });
    let app = Router::new()
        .route(
            "/v1/api.list",
            post({
                let reply = Json(list.clone());
                move || async { reply }
            }),
        )
        .route(
            "/v1/api.describe",
            post({
                let reply = Json(detail.clone());
                move || async { reply }
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for (args, expected) in [
        (vec!["list", "--json"], Some(list)),
        (vec!["describe", "test.query", "--json"], Some(detail)),
        (vec!["list"], None),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_miso"))
            .env_clear()
            .env("MISO_URL", &url)
            .env("MISO_TOKEN", "client-fixture")
            .arg("api")
            .args(&args)
            .output()
            .await
            .unwrap();
        assert!(out.status.success(), "{args:?} failed");
        if let Some(expected) = expected {
            assert_eq!(
                serde_json::from_slice::<Value>(&out.stdout).unwrap(),
                expected
            );
        } else {
            let line = String::from_utf8(out.stdout).unwrap();
            assert!(line.contains("test.query") && line.contains("Synthetic method"));
        }
    }
    server.abort();
}
