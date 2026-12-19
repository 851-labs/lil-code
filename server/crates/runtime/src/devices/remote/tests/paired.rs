//! Two isolated device identities with real encrypted profiles and loopback QUIC.

use crate::{App, Providers, db::Db, devices, error::Result, transport::Transport};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::time::timeout;

pub(in crate::devices::remote) async fn device(path: &Path) -> Arc<App> {
    let db = Db::open(path, "isolated retry test profile").unwrap();
    let net = Transport::bind(db.transport_key(), ([127, 0, 0, 1], 0).into())
        .await
        .unwrap();
    devices::init(&db, net.address()).unwrap();
    let owner = *blake3::hash(crate::token().as_bytes()).as_bytes();
    App::new(db, Providers::default(), Some(net), owner)
}

pub(in crate::devices::remote) async fn call(
    app: &Arc<App>,
    name: &'static str,
    input: Value,
) -> Result<Value> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || app.execute(app.owner, name, input))
        .await
        .unwrap()
}

pub(super) async fn snapshot(host: &Arc<App>, receipt: &Value, status: &str) -> Value {
    let mut changes = host.bus.subscribe();
    let query = json!({"threadId":receipt["threadId"]});
    timeout(Duration::from_secs(10), async {
        loop {
            let state = host
                .execute(host.owner, "thread.read", query.clone())
                .unwrap();
            assert_eq!(state["thread"]["turnId"], receipt["turnId"]);
            if state["thread"]["status"] == status {
                return state;
            }
            changes.recv().await.unwrap();
        }
    })
    .await
    .expect("no committed progress")
}

pub(super) async fn paired_start_request(
    host: &Arc<App>,
    controller: &Arc<App>,
    root: &Path,
) -> Value {
    let invite = call(host, "device.invite", json!({"requestId":"invite"}))
        .await
        .unwrap();
    call(
        controller,
        "device.join",
        json!({"requestId":"join","code":invite["code"]}),
    )
    .await
    .unwrap();
    let folder = root.join("project");
    std::fs::create_dir(&folder).unwrap();
    let project = call(
        host,
        "project.register",
        json!({"requestId":"register","path":folder,"trusted":true}),
    )
    .await
    .unwrap();
    json!({
        "requestId": "start",
        "ownerId": host.lock().unwrap().id(),
        "projectId": project["projectId"],
        "agent": "fake",
        "prompt": "ask"
    })
}
