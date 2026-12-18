//! Exercise owner routing over two real HTTP processes and the paired QUIC link.
use super::*;

async fn rejected(client: &Device, method: &str, input: &Value, status: StatusCode, code: &str) {
    let (actual, body) = client.request(&client.token, method, input).await;
    assert_eq!(actual, status, "{method}: {body}");
    assert_eq!(body["error"]["code"], code, "{method}");
}

async fn pair(root: &Path) -> (Device, Device, Value) {
    let a = Device::start(root, "host").await;
    let b = Device::start(root, "controller").await;
    b.join(&a.invite("invite").await).await;
    let path = root.join("demo");
    fs::create_dir(&path).unwrap();
    let id = a
        .ok(
            "project.register",
            json!({
                "requestId":"register", "path": path, "trusted":true
            }),
        )
        .await["projectId"]
        .clone();
    (a, b, id)
}

#[tokio::test]
async fn live_commands_deduplicate_under_device_identity_and_expire_on_cancel() {
    let temp = tempdir().unwrap();
    let (a, b, project) = pair(temp.path()).await;
    let methods = [
        "remote.thread.start",
        "remote.turn.start",
        "remote.turn.cancel",
    ];
    let token = b
        .ok(
            "client.issue",
            json!({"requestId":"issue","scopes":["approve","run","read"]}),
        )
        .await;
    for method in methods {
        let description = b.ok("api.describe", json!({"method":method})).await;
        assert_eq!(description["method"]["grant"], "admin");
        assert!(description["inputSchema"]["properties"]["ownerId"].is_object());
        let (status, _) = b
            .request(
                token["token"].as_str().unwrap(),
                method,
                &description["example"],
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    // "register" is already used by the local owner on A. It is a distinct
    // idempotency key for B. The controller needs no local project binding.
    let start = json!({"ownerId":a.id,"requestId":"register","projectId":project,"agent":"fake","prompt":"hello"});
    let mut forged = start.clone();
    forged["grant"] = json!("admin");
    rejected(
        &b,
        methods[0],
        &forged,
        StatusCode::BAD_REQUEST,
        "invalid_params",
    )
    .await;
    let (first, retry) = tokio::join!(
        b.ok(methods[0], start.clone()),
        b.ok(methods[0], start.clone())
    );
    assert_eq!(first, retry);
    assert_eq!(
        a.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let mut changed = start.clone();
    changed["prompt"] = json!("changed");
    rejected(
        &b,
        methods[0],
        &changed,
        StatusCode::CONFLICT,
        "request_conflict",
    )
    .await;
    rejected(
        &b,
        "preferences.set",
        &json!({"requestId":"register","key":"theme","value":"dark"}),
        StatusCode::CONFLICT,
        "request_conflict",
    )
    .await;
    let id = &first["threadId"];
    let read = json!({"threadId":id});
    let completed = a
        .until("thread.read", read.clone(), |v| {
            v["thread"]["status"] == "completed"
        })
        .await;
    assert_eq!(completed["thread"]["ownerId"], a.id);
    let next = json!({"ownerId":a.id,"requestId":"follow","threadId":id,"prompt":"wait"});
    let second = b.ok(methods[1], next.clone()).await;
    assert_eq!(second, b.ok(methods[1], next.clone()).await);
    let mut stop =
        json!({"ownerId":a.id,"requestId":"stop-old","threadId":id,"turnId":first["turnId"]});
    rejected(&b, methods[2], &stop, StatusCode::CONFLICT, "stale_turn").await;
    stop["turnId"] = second["turnId"].clone();
    stop["requestId"] = json!("stop");
    assert_eq!(b.ok(methods[2], stop.clone()).await["ok"], true);
    assert_eq!(b.ok(methods[2], stop).await["ok"], true);
    let cancelled = a
        .until("thread.read", read.clone(), |v| {
            v["thread"]["status"] == "cancelled"
        })
        .await;
    assert_eq!(cancelled["turns"].as_array().unwrap().len(), 2);
    // Both processes lose their in-memory state and owner bearer tokens.
    b.stop().await;
    a.stop().await;
    let a = Device::start(temp.path(), "host").await;
    let b = Device::start(temp.path(), "controller").await;
    assert_eq!(b.ok(methods[0], start.clone()).await, first);
    assert_eq!(b.ok(methods[1], next).await, second);
    assert_eq!(
        a.ok("thread.read", read).await["turns"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    a.ok(
        "device.revoke",
        json!({"requestId":"remove","deviceId":b.id}),
    )
    .await;
    // A removed device still has its old local roster and retry fingerprints.
    // The active execution owner must reject even an identical known command.
    rejected(&b, methods[0], &start, StatusCode::FORBIDDEN, "forbidden").await;
    b.stop().await;
    a.stop().await;
}

#[tokio::test]
async fn only_the_execution_owner_can_grant_checkout_trust() {
    let temp = tempdir().unwrap();
    let (a, b, project) = pair(temp.path()).await;
    b.until("project.list", json!({}), |v| {
        v["projects"][0]["projectId"] == project
    })
    .await;
    let mut start = json!({"ownerId":b.id,"requestId":"unbound","projectId":project,"agent":"fake","prompt":"hello"});
    rejected(
        &a,
        "remote.thread.start",
        &start,
        StatusCode::CONFLICT,
        "checkout_unavailable",
    )
    .await;
    let path = temp.path().join("local");
    fs::create_dir(&path).unwrap();
    let mut bind = json!({"requestId":"bind","projectId":project,"path":path,"trusted":false});
    b.ok("project.bind", bind.clone()).await;
    start["requestId"] = json!("untrusted");
    rejected(
        &a,
        "remote.thread.start",
        &start,
        StatusCode::CONFLICT,
        "untrusted",
    )
    .await;
    // No project binding, privilege flag or arbitrary method can be smuggled.
    for field in [
        "path", "trusted", "method", "sender", "address", "grant", "clientId",
    ] {
        let mut malicious = start.clone();
        malicious["requestId"] = json!("malformed");
        malicious[field] = json!("project.bind");
        rejected(
            &a,
            "remote.thread.start",
            &malicious,
            StatusCode::BAD_REQUEST,
            "invalid_params",
        )
        .await;
    }
    rejected(
        &a,
        "remote.project.bind",
        &bind,
        StatusCode::NOT_FOUND,
        "method_not_found",
    )
    .await;
    bind["trusted"] = json!(true);
    bind["requestId"] = json!("trust");
    b.ok("project.bind", bind).await;
    start["requestId"] = json!("now-trusted");
    let receipt = a.ok("remote.thread.start", start).await;
    let done = b
        .until(
            "thread.read",
            json!({"threadId":receipt["threadId"]}),
            |v| v["thread"]["status"] == "completed",
        )
        .await;
    assert_eq!(done["thread"]["ownerId"], b.id);
    assert_eq!(
        done["thread"]["path"],
        path.canonicalize().unwrap().to_str().unwrap()
    );
    a.stop().await;
    b.stop().await;
}
