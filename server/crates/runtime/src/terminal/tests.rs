//! Resize calls update the PTY outside SQLite. A stale repeat must never
//! overwrite a later window size, even after the first reply was lost.
use crate::{Providers, open};
use lil_code_store::testing::Faults;
use serde_json::json;

#[tokio::test]
async fn a_failed_resize_receipt_cannot_change_or_repeat_the_window_size() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    let checkout = root.path().join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    let password = "temporary terminal profile";
    let (runtime, _, control) = open(&profile, password, Providers::default(), None, false)
        .await
        .unwrap();
    let app = control.app();
    let call = |method, data| app.execute(app.owner, method, data);
    let project = call(
        "project.register",
        json!({"requestId":"register","path":checkout,"trusted":true}),
    )
    .unwrap();
    let terminal = call(
        "terminal.open",
        json!({
            "requestId":"open", "projectId": project["projectId"], "columns":80,"rows":24
        }),
    )
    .unwrap();
    let id = &terminal["terminalId"];
    let current = || {
        call("terminal.read", json!({"terminalId":id,"cursor":0})).unwrap()["terminal"]["columns"]
            .clone()
    };
    let resize =
        |request, columns| json!({"requestId":request,"terminalId":id,"columns":columns,"rows":24});
    let first = resize("first", 100);
    let second = resize("second", 120);
    let third = resize("third", 140);
    let send = |data| call("terminal.resize", data);

    app.lock().unwrap().fail_receipt_writes(true).unwrap();
    let error = send(first.clone()).unwrap_err();
    app.lock().unwrap().fail_receipt_writes(false).unwrap();
    assert_eq!(error.code, "internal");
    assert_eq!(current(), 80);
    let saved = send(first.clone()).unwrap();
    assert_eq!(current(), 100);
    send(second).unwrap();
    assert_eq!(send(first).unwrap(), saved);
    assert_eq!(current(), 120);

    app.lock().unwrap().fail_receipt_completion().unwrap();
    assert_eq!(send(third.clone()).unwrap_err().code, "resize_uncertain");
    assert_eq!(current(), 140);
    assert_eq!(send(third.clone()).unwrap_err().code, "resize_uncertain");
    assert_eq!(
        send(resize("third", 160)).unwrap_err().code,
        "request_conflict"
    );
    control.shutdown().await;
    drop((app, runtime));
    let (_runtime, _, control) = open(&profile, password, Providers::default(), None, false)
        .await
        .unwrap();
    let app = control.app();
    assert_eq!(
        app.execute(app.owner, "terminal.resize", third)
            .unwrap_err()
            .code,
        "resize_uncertain"
    );
    control.shutdown().await;
}
