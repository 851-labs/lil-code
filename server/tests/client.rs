//! Verify the public Rust client against a separate server process.

mod support;

use lil_code_client::{Client, Error, Event};
use lil_code_protocol::{
    Empty, Register,
    methods::{PROJECT_LIST, PROJECT_REGISTER, SERVER_HELLO},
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
    let mut stream = reader.events().await.unwrap();
    assert!(matches!(
        timeout(LIMIT, stream.next()).await.unwrap().unwrap(),
        Some(Event::Ready)
    ));

    let input = Register {
        request_id: "create".into(),
        name: Some("Fixture".into()),
        path: folder.to_str().unwrap().to_owned(),
        trusted: false,
    };
    let created = owner.request(PROJECT_REGISTER, &input).await.unwrap();
    let changed = timeout(LIMIT, stream.next()).await.unwrap().unwrap();
    assert!(
        matches!(changed, Some(Event::Changed(hint)) if hint.project_id == Some(created.project_id.clone()))
    );
    drop(stream);
    let mut reconnected = reader.events().await.unwrap();
    assert!(matches!(
        timeout(LIMIT, reconnected.next()).await.unwrap().unwrap(),
        Some(Event::Ready)
    ));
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
        reader.events().await,
        Err(Error::Rejected { status: 401, .. })
    ));
    server.child.kill().await.unwrap();
}
