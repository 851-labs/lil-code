//! Pair two real services over loopback. Each owner runs a different
//! conversation. Changes made offline must never exchange those owners.

use super::{Device, StatusCode, Value, json, tempdir};

async fn start(device: &Device, name: &str, project: &Value) -> Value {
    let account = device
        .ok(
            "account.save",
            json!({
                "requestId":"account","name":name,"agent":"fake","auth":"none"
            }),
        )
        .await;
    let receipt = device.ok("thread.start",json!({
        "requestId":"start","accountId":account["accountId"],"prompt":name,"projectId":project
    })).await;
    device
        .until(
            "thread.read",
            json!({"threadId":receipt["threadId"]}),
            |snapshot| snapshot["thread"]["status"] == "completed",
        )
        .await["thread"]
        .clone()
}

async fn organize(device: &Device, token: &str, method: &str, params: Value) {
    let (status, result) = device.request(token, method, &params).await;
    assert_eq!(status, StatusCode::OK, "{method}");
    assert_eq!(result, json!({"ok":true}));
}

async fn verify(device: &Device, expected: &Value, a: &Value, b: &Value) {
    device
        .until("sidebar.read", json!({}), |v| v == expected)
        .await;
    let list = device
        .until("thread.list", json!({"includeArchived":true}), |v| {
            v["threads"].as_array().is_some_and(|threads| {
                threads.len() == 2 && threads.contains(a) && threads.contains(b)
            })
        })
        .await;
    for thread in list["threads"].as_array().unwrap() {
        let snapshot = device
            .ok("thread.read", json!({"threadId":thread["threadId"]}))
            .await;
        assert_eq!(snapshot["thread"], *thread);
        assert_eq!(snapshot["turns"].as_array().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn offline_organization_converges_across_hosts_without_rerouting_turns() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let laptop = Device::start(root, "laptop").await;
    let mini = Device::start(root, "mini").await;
    mini.join(&laptop.invite("pair").await).await;
    let project = root.join("checkout");
    std::fs::create_dir(&project).unwrap();
    let registered = laptop
        .ok(
            "project.register",
            json!({"requestId":"project","path":project}),
        )
        .await;
    let mut a = start(&laptop, "Laptop account", &registered["projectId"]).await;
    let b = start(&mini, "Mini account", &Value::Null).await;
    assert_eq!(a["ownerId"], laptop.id);
    assert_eq!(b["ownerId"], mini.id);
    assert_ne!(a["accountId"], b["accountId"]);
    let x = laptop
        .ok("section.create", json!({"requestId":"x","name":"Work"}))
        .await["sectionId"]
        .clone();
    let y = laptop
        .ok("section.create", json!({"requestId":"y","name":"Empty"}))
        .await["sectionId"]
        .clone();
    laptop.ok("thread.update",json!({
        "requestId":"place","threadId":a["threadId"],"placement":{"kind":"section","sectionId":x}
    })).await;
    let initial = json!({"groupBy":"none","pinnedThreadIds":[],"sections":[
        {"sectionId":x,"name":"Work","threadIds":[a["threadId"]]},
        {"sectionId":y,"name":"Empty","threadIds":[]}
    ]});
    verify(&laptop, &initial, &a, &b).await;
    verify(&mini, &initial, &a, &b).await;
    laptop.stop().await;

    let grant = mini
        .ok(
            "client.issue",
            json!({"requestId":"grant","scopes":["read","organize"]}),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    organize(
        &mini,
        token,
        "section.rename",
        json!({"requestId":"rename","sectionId":x,"name":"Review"}),
    )
    .await;
    organize(
        &mini,
        token,
        "sidebar.group",
        json!({"requestId":"group","groupBy":"host"}),
    )
    .await;
    organize(
        &mini,
        token,
        "thread.update",
        json!({"requestId":"title","threadId":a["threadId"],"title":"Shared review"}),
    )
    .await;
    organize(
        &mini,
        token,
        "thread.update",
        json!({
            "requestId":"drag","threadId":b["threadId"],
            "placement":{"kind":"section","sectionId":x,"beforeThreadId":a["threadId"]}
        }),
    )
    .await;
    let send = json!({"requestId":"send","threadId":a["threadId"],"prompt":"blocked"});
    assert_eq!(
        mini.request(token, "turn.start", &send).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        mini.request(&mini.token, "turn.start", &send).await.1["error"]["code"],
        "wrong_owner"
    );
    mini.stop().await;

    let laptop = Device::start(root, "laptop").await;
    assert_eq!(laptop.ok("sidebar.read", json!({})).await, initial);
    laptop
        .ok(
            "section.move",
            json!({"requestId":"order","sectionId":y,"beforeSectionId":x}),
        )
        .await;
    laptop
        .ok(
            "thread.update",
            json!({"requestId":"pin","threadId":a["threadId"],"pinned":true}),
        )
        .await;
    let mini = Device::start(root, "mini").await;
    a["pinned"] = json!(true);
    a["title"] = json!("Shared review");
    let mut expected = json!({"groupBy":"host","pinnedThreadIds":[a["threadId"]],"sections":[
        {"sectionId":y,"name":"Empty","threadIds":[]},
        {"sectionId":x,"name":"Review","threadIds":[b["threadId"]]}
    ]});
    verify(&laptop, &expected, &a, &b).await;
    verify(&mini, &expected, &a, &b).await;
    organize(
        &mini,
        token,
        "thread.update",
        json!({"requestId":"unpin","threadId":a["threadId"],"pinned":false}),
    )
    .await;
    a["pinned"] = json!(false);
    expected["pinnedThreadIds"] = json!([]);
    expected["sections"][1]["threadIds"] = json!([b["threadId"], a["threadId"]]);
    verify(&laptop, &expected, &a, &b).await;
    verify(&mini, &expected, &a, &b).await;
    laptop.stop().await;
    mini.stop().await;
}
