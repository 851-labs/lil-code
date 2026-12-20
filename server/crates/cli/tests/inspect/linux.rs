//! Exercise the real Linux mount policy with a scratch login and a scripted ELF.
use super::{LIMIT, Server, peer, sandbox_available};
use reqwest::StatusCode;
use serde_json::json;
use std::{
    fs::{self, DirBuilder, Permissions},
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    time::Duration,
};
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn claude_replaces_its_own_login_without_making_it_a_checkout() {
    if !sandbox_available() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let cli = peer(temp.path());
    let server = Server::boot(&cli, &cli, None, true).await;
    let home = server._temp.path().join("home");
    let directory = home.join(".local/share/lil-code/claude");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .unwrap();
    let login = directory.join(".credentials.json");
    fs::write(&login, b"test-only").unwrap();
    fs::set_permissions(&login, Permissions::from_mode(0o600)).unwrap();
    fs::write(directory.join("test-only"), b"isolated").unwrap();
    fs::write(home.join("ordinary-home"), b"outside").unwrap();
    fs::create_dir(home.join(".claude")).unwrap();
    let initial_inode = login.metadata().unwrap().ino();

    for (index, blocked) in [&directory, directory.parent().unwrap()]
        .into_iter()
        .enumerate()
    {
        server
            .request(
                &server.owner,
                "project.register",
                json!({"requestId":format!("block-{index}"),"path":blocked,"trusted":true}),
                StatusCode::FORBIDDEN,
            )
            .await;
    }
    let account = server
        .call(
            "account.save",
            json!({"requestId":"account","name":"Sample","agent":"claude"}),
        )
        .await;
    let aid = &account["accountId"];
    server
        .call(
            "account.bind",
            json!({"requestId":"bind","accountId":aid,"connected":true}),
        )
        .await;
    let probe = json!({"agent":"claude","accountId":aid});
    let inspection = server.call("agent.inspect", probe.clone()).await;
    assert_eq!(inspection["status"], "ready", "{inspection}");
    assert_ne!(login.metadata().unwrap().ino(), initial_inode);

    let project = server
        .call(
            "project.register",
            json!({
                "requestId":"project", "path":temp.path(),"trusted":true
            }),
        )
        .await;
    let start = server
        .call(
            "thread.start",
            json!({
                "requestId":"run","agent":"claude","accountId":aid,
                "projectId":project["projectId"], "access":"none","prompt":"hello"
            }),
        )
        .await;
    let transcript = timeout(LIMIT, async {
        loop {
            let data = server
                .call("thread.read", json!({"threadId":start["threadId"]}))
                .await;
            if data["thread"]["status"] != "running" {
                break data;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(transcript["thread"]["status"], "completed", "{transcript}");
    assert!(transcript["thread"]["path"].is_null());
    assert_eq!(transcript["items"][1]["text"], "test-answer");
    assert_eq!(login.metadata().unwrap().mode() & 0o777, 0o600);
    fs::remove_file(login).unwrap();
    assert_eq!(
        server.call("agent.inspect", probe).await["status"],
        "reauthenticationRequired"
    );
}
