//! Exercise owner routing over two real HTTP processes and the paired QUIC link.
use super::*;

const START: &str = "remote.thread.start";
const FOLLOW: &str = "remote.turn.start";
const STOP: &str = "remote.turn.cancel";
const LIST: &str = "remote.approval.list";
const ANSWER: &str = "remote.approval.respond";

async fn rejected(client: &Device, method: &str, input: &Value, status: StatusCode, code: &str) {
    let (actual, body) = client.request(&client.token, method, input).await;
    assert_eq!(actual, status, "{method}: {body}");
    assert_eq!(body["error"]["code"], code, "{method}");
}

async fn pair(root: &Path) -> (Device, Device, Value) {
    pair_with(root, &[]).await
}

async fn pair_with(root: &Path, options: &[&str]) -> (Device, Device, Value) {
    let a = Device::configured(root, "host", options).await;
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
async fn an_unavailable_remote_agent_reports_where_to_check_without_starting() {
    let temp = tempdir().unwrap();
    let (owner, controller, project) = pair(temp.path()).await;
    let start = json!({
        "requestId":"no-agent","ownerId":owner.id,"projectId":project,
        "agent":"codex","prompt":"hello"
    });
    let (status, body) = controller.request(&controller.token, START, &start).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "agent_unavailable");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("agent.inspect") && message.contains("other machine"));
    assert_eq!(
        owner.ok("thread.list", json!({})).await["threads"],
        json!([])
    );
}

async fn bind_subscription(host: &Device, agent: &str) -> Value {
    let account = host
        .ok(
            "account.save",
            json!({"requestId":format!("save-{agent}"), "agent":agent, "name":agent,
                "auth":"subscription"}),
        )
        .await;
    assert_eq!(account["auth"], "subscription");
    let bind = json!({
        "requestId":format!("bind-{agent}"), "accountId":account["accountId"], "connected":true
    });
    assert_eq!(
        host.ok("account.bind", bind).await["credentialStatus"],
        "localLogin"
    );
    account
}

#[tokio::test]
async fn paired_subscriptions_respect_the_execution_hosts_network_setting() {
    let root = tempdir().unwrap();
    let options = ["--codex", "/usr/bin/false", "--claude", "/usr/bin/false"];
    let (host, controller, project) = pair_with(root.path(), &options).await;
    for agent in ["codex", "claude"] {
        let account = bind_subscription(&host, agent).await;
        let start = json!({
            "requestId":format!("start-{agent}"), "projectId":project, "agent":agent,
            "accountId":account["accountId"], "ownerId":host.id, "prompt":"hello"
        });
        rejected(
            &controller,
            START,
            &start,
            StatusCode::CONFLICT,
            "network_disabled",
        )
        .await;
    }
    assert_eq!(
        host.ok("thread.list", json!({})).await["threads"],
        json!([])
    );
    host.stop().await;
    controller.stop().await;
}

#[tokio::test]
async fn two_members_can_use_the_hosts_default_account_while_the_founder_is_offline() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let (founder, controller, project) = pair(root).await;
    let options = ["--codex", "/usr/bin/false", "--provider-network"];
    let host = Device::configured(root, "worker", &options).await;
    host.join(&founder.invite("worker").await).await;
    controller
        .until("device.list", json!({}), |v| {
            v["devices"]
                .as_array()
                .unwrap()
                .iter()
                .any(|device| device["deviceId"] == host.id && device["lastSync"].is_u64())
        })
        .await;
    founder.stop().await;

    // The two remaining devices must sync the new account and dispatch the
    // request directly. Only the execution host can trust its own checkout.
    let account = bind_subscription(&host, "codex").await;
    controller.received(&account).await;
    // The worker has neither a project binding nor a trusted checkout.
    // A folderless request still resolves the account on that device and
    // replicates the thread, including its sign-in failure, to the caller.
    let chat = json!({"requestId":"folderless","ownerId":host.id,
        "accountId":account["accountId"],"prompt":"hello"});
    let receipt = controller.ok(START, chat.clone()).await;
    assert_eq!(controller.ok(START, chat).await, receipt);
    let replica = controller
        .until(
            "thread.read",
            json!({"threadId":receipt["threadId"]}),
            |v| v["thread"]["status"] == "failed",
        )
        .await;
    assert_eq!(replica["thread"]["ownerId"], host.id);
    assert_eq!(replica["thread"]["accountId"], account["accountId"]);
    assert_eq!(replica["thread"]["agent"], "codex");
    assert_eq!(replica["thread"].get("projectId"), Some(&Value::Null));
    assert_eq!(replica["thread"]["access"], "none");
    assert_eq!(replica["turns"][0]["error"], "reauth_required");
    host.set("defaultAgent", "codex").await;
    host.set("defaultAccountId", account["accountId"].as_str().unwrap())
        .await;
    host.until("project.list", json!({}), |v| {
        v["projects"][0]["projectId"] == project
    })
    .await;
    let path = root.join("worker-demo");
    fs::create_dir(&path).unwrap();
    let mut bind = json!({"requestId":"bind","projectId":project,"path":path,"trusted":false});
    host.ok("project.bind", bind.clone()).await;
    let mut start = json!({
        "requestId":"denied", "ownerId":host.id, "projectId":project, "prompt":"hello",
        "access":"read"
    });
    rejected(
        &controller,
        START,
        &start,
        StatusCode::CONFLICT,
        "untrusted",
    )
    .await;
    bind["trusted"] = json!(true);
    bind["requestId"] = json!("trust");
    host.ok("project.bind", bind).await;
    start["requestId"] = json!("accepted");
    let receipt = controller.ok(START, start).await;

    // This fixture deliberately has no real login. Fail on the selected
    // provider instead of running the fake agent or using another device.
    let result = controller
        .until(
            "thread.read",
            json!({"threadId":receipt["threadId"]}),
            |v| v["thread"]["status"] == "failed",
        )
        .await;
    assert_eq!(result["thread"]["ownerId"], host.id);
    assert_eq!(result["thread"]["accountId"], account["accountId"]);
    assert_eq!(result["turns"][0]["error"], "reauth_required");
    host.stop().await;
    controller.stop().await;
}

#[tokio::test]
async fn only_full_members_can_request_the_hosts_subscription_and_retry() {
    let root = tempdir().unwrap();
    // No login exists in this private HOME. The host must admit the operation,
    // then report a sign-in failure without using a real provider.
    let options = ["--codex", "/usr/bin/false", "--provider-network"];
    let (host, controller, project) = pair_with(root.path(), &options).await;
    let account = bind_subscription(&host, "codex").await;
    controller.received(&account).await;
    let input = json!({
        "requestId":"run", "projectId":project, "agent":"codex",
        "accountId":account["accountId"], "ownerId":host.id, "prompt":"hello"
    });
    let first = controller.ok(START, input.clone()).await;
    assert_eq!(controller.ok(START, input.clone()).await, first);
    let read = json!({"threadId":first["threadId"]});
    let failed = host
        .until("thread.read", read.clone(), |s| {
            s["thread"]["status"] == "failed"
        })
        .await;
    assert_eq!(failed["turns"][0]["error"], "reauth_required");
    assert_eq!(failed["thread"]["ownerId"], host.id);
    assert_eq!(failed["thread"]["access"], "none");
    assert!(failed["thread"]["path"].is_null());

    let next = json!({"requestId":"retry","threadId":first["threadId"],"prompt":"again"});
    let issue = json!({
        "requestId":"client", "accountId":account["accountId"],
        "projectId":project, "scopes":["run"]
    });
    let client = host.ok("client.issue", issue).await;
    let (status, _) = host
        .request(client["token"].as_str().unwrap(), "turn.start", &next)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut follow = next;
    follow["ownerId"] = json!(host.id);
    follow["access"] = json!("edit");
    follow["expectedHeadTurnId"] = first["turnId"].clone();
    let second = controller.ok(FOLLOW, follow.clone()).await;
    assert_eq!(controller.ok(FOLLOW, follow.clone()).await, second);
    assert_eq!(second["threadId"], first["threadId"]);
    assert_ne!(second["turnId"], first["turnId"]);
    let done = host
        .until("thread.read", read, |s| s["thread"]["status"] == "failed")
        .await;
    assert_eq!(done["turns"].as_array().unwrap().len(), 2);
    assert_eq!(done["thread"]["access"], "edit");
    assert_eq!(done["turns"][1]["error"], "reauth_required");

    host.ok(
        "device.revoke",
        json!({"requestId":"remove","deviceId":controller.id}),
    )
    .await;
    for (method, request) in [(START, input), (FOLLOW, follow)] {
        rejected(
            &controller,
            method,
            &request,
            StatusCode::FORBIDDEN,
            "forbidden",
        )
        .await;
    }
    controller.stop().await;
    host.stop().await;
}

#[tokio::test]
async fn live_commands_deduplicate_under_device_identity_and_expire_on_cancel() {
    let temp = tempdir().unwrap();
    let (a, b, project) = pair(temp.path()).await;
    rejected(
        &b,
        "client.issue",
        &json!({"requestId":"private-scope","scopes":["run","pairedRun"]}),
        StatusCode::BAD_REQUEST,
        "invalid_params",
    )
    .await;
    let token = b
        .ok(
            "client.issue",
            json!({"requestId":"issue","scopes":["approve","run","read"]}),
        )
        .await;
    for method in [START, FOLLOW, STOP, LIST, ANSWER] {
        let description = b.ok("api.describe", json!({"method":method})).await;
        assert_eq!(description["method"]["grant"], "admin");
        assert!(description["inputSchema"]["properties"]["ownerId"].is_object());
        assert_eq!(description["inputSchema"]["additionalProperties"], false);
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
    let start = json!({"ownerId":a.id,"requestId":"register","projectId":project,
        "agent":"fake","prompt":"ask","access":"edit"});
    let mut forged = start.clone();
    forged["grant"] = json!("admin");
    rejected(
        &b,
        START,
        &forged,
        StatusCode::BAD_REQUEST,
        "invalid_params",
    )
    .await;
    let (first, retry) = tokio::join!(b.ok(START, start.clone()), b.ok(START, start.clone()));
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
        START,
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
    let list = json!({"ownerId":a.id,"threadId":id});
    let live = b
        .until(LIST, list.clone(), |v| v["pending"][0].is_object())
        .await;
    let host = a.ok("thread.read", read.clone()).await;
    assert_eq!(host["thread"]["ownerId"], a.id);
    assert_eq!(live["ownerId"], a.id);
    assert_eq!(live["pending"], host["pending"]);
    assert_eq!(live["pending"][0]["scope"], "once");
    assert_eq!(live["pending"][0]["action"]["kind"], "demo");
    let replica = b
        .until("thread.read", read.clone(), |v| {
            v["thread"]["status"] == "waiting"
        })
        .await;
    assert_eq!(replica["pending"], json!([]));
    assert!(replica["thread"]["path"].is_null());
    // Even a paired device cannot route through a replica or back to itself.
    rejected(
        &a,
        LIST,
        &json!({"ownerId":b.id,"threadId":id}),
        StatusCode::CONFLICT,
        "wrong_owner",
    )
    .await;
    rejected(&a, LIST, &list, StatusCode::BAD_REQUEST, "invalid_params").await;
    let answer = json!({"ownerId":a.id,"threadId":id,"turnId":first["turnId"],"requestId":"approve",
                        "approvalId":live["pending"][0]["approvalId"],"decision":"allowOnce"});
    let mut wrong = answer.clone();
    wrong["approvalId"] = json!("another-action");
    wrong["requestId"] = json!("wrong");
    rejected(&b, ANSWER, &wrong, StatusCode::CONFLICT, "stale_approval").await;
    assert_eq!(b.ok(ANSWER, answer.clone()).await["ok"], true);
    let done = a
        .until("thread.read", read.clone(), |v| {
            v["thread"]["status"] == "completed"
        })
        .await;
    assert!(
        done["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["kind"] == "tool" && i["output"] == "approved")
    );
    assert_eq!(b.ok(ANSWER, answer.clone()).await["ok"], true);
    assert_eq!(b.ok(LIST, list.clone()).await["pending"], json!([]));
    let mut stale = answer.clone();
    stale["requestId"] = json!("stale");
    rejected(&b, ANSWER, &stale, StatusCode::CONFLICT, "stale_approval").await;
    let next = json!({"ownerId":a.id,"requestId":"follow","threadId":id,"prompt":"ask"});
    let second = b.ok(FOLLOW, next.clone()).await;
    assert_eq!(second, b.ok(FOLLOW, next.clone()).await);
    let live = b
        .until(LIST, list.clone(), |v| {
            v["pending"][0]["turnId"] == second["turnId"]
        })
        .await;
    let mut stop =
        json!({"ownerId":a.id,"requestId":"stop-old","threadId":id,"turnId":first["turnId"]});
    rejected(&b, STOP, &stop, StatusCode::CONFLICT, "stale_turn").await;
    stop["turnId"] = second["turnId"].clone();
    stop["requestId"] = json!("stop");
    assert_eq!(b.ok(STOP, stop.clone()).await["ok"], true);
    assert_eq!(b.ok(STOP, stop).await["ok"], true);
    stale["requestId"] = json!("late");
    stale["turnId"] = second["turnId"].clone();
    stale["approvalId"] = live["pending"][0]["approvalId"].clone();
    rejected(&b, ANSWER, &stale, StatusCode::CONFLICT, "stale_approval").await;
    let cancelled = a
        .until("thread.read", read.clone(), |v| {
            v["thread"]["status"] == "cancelled"
        })
        .await;
    assert_eq!(cancelled["turns"].as_array().unwrap().len(), 2);
    assert_eq!(b.ok(LIST, list).await["pending"], json!([]));
    // Both processes lose their in-memory state and owner bearer tokens.
    b.stop().await;
    a.stop().await;
    let a = Device::start(temp.path(), "host").await;
    let b = Device::start(temp.path(), "controller").await;
    assert_eq!(b.ok(START, start.clone()).await, first);
    assert_eq!(b.ok(FOLLOW, next).await, second);
    assert_eq!(b.ok(ANSWER, answer).await["ok"], true);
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
    rejected(&b, START, &start, StatusCode::FORBIDDEN, "forbidden").await;
    rejected(
        &a,
        LIST,
        &json!({"ownerId":b.id,"threadId":id}),
        StatusCode::FORBIDDEN,
        "forbidden",
    )
    .await;
    b.stop().await;
    a.stop().await;
}

#[tokio::test]
async fn unavailable_owner_never_returns_cached_actions_or_queues_work() {
    let temp = tempdir().unwrap();
    let (a, b, project) = pair(temp.path()).await;
    let start = json!({"ownerId":a.id,"requestId":"approve-me","projectId":project,
        "agent":"fake","prompt":"ask","access":"edit"});
    let first = b.ok(START, start.clone()).await;
    let list = json!({"ownerId":a.id,"threadId":first["threadId"]});
    let pending = b
        .until(LIST, list.clone(), |v| v["pending"][0].is_object())
        .await;
    let answer = json!({"ownerId":a.id,"threadId":first["threadId"],"turnId":first["turnId"],
        "requestId":"late","approvalId":pending["pending"][0]["approvalId"],"decision":"allowOnce"});
    let mut new_thread = start.clone();
    new_thread["requestId"] = json!("offline");
    a.stop().await;
    let unavailable = StatusCode::SERVICE_UNAVAILABLE;
    let local = async {
        sleep(Duration::from_millis(150)).await;
        timeout(Duration::from_secs(2), b.ok("server.hello", json!({})))
            .await
            .expect("an outbound dial blocked local database access");
    };
    tokio::join!(
        rejected(&b, LIST, &list, unavailable, "owner_unavailable"),
        rejected(&b, ANSWER, &answer, unavailable, "owner_unavailable"),
        rejected(&b, START, &new_thread, unavailable, "owner_unavailable"),
        rejected(&b, START, &start, unavailable, "owner_unavailable"),
        local
    );
    let a = Device::start(temp.path(), "host").await;
    let state = a
        .ok("thread.read", json!({"threadId":first["threadId"]}))
        .await;
    assert_eq!(state["thread"]["status"], "interrupted");
    assert_eq!(b.ok(LIST, list.clone()).await["pending"], json!([]));
    rejected(&b, ANSWER, &answer, StatusCode::CONFLICT, "stale_approval").await;
    // Let a regular replication cycle complete. Previously unavailable starts
    // must never be applied as a side effect of reconnecting.
    b.until("thread.read", json!({"threadId":first["threadId"]}), |v| {
        v["thread"]["status"] == "interrupted"
    })
    .await;
    assert_eq!(
        a.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let next = b.ok(START, new_thread).await;
    let list = json!({"ownerId":a.id,"threadId":next["threadId"]});
    let pending = b
        .until(LIST, list.clone(), |v| v["pending"][0].is_object())
        .await;
    a.ok(
        "device.revoke",
        json!({"requestId":"remove","deviceId":b.id}),
    )
    .await;
    let answer = json!({"ownerId":a.id,"threadId":next["threadId"],"turnId":next["turnId"],
        "requestId":"revoked","approvalId":pending["pending"][0]["approvalId"],"decision":"allowOnce"});
    rejected(&b, LIST, &list, StatusCode::FORBIDDEN, "forbidden").await;
    rejected(&b, ANSWER, &answer, StatusCode::FORBIDDEN, "forbidden").await;
    let unchanged = a
        .ok("thread.read", json!({"threadId":next["threadId"]}))
        .await;
    assert_eq!(unchanged["pending"], pending["pending"]);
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
    let mut start = json!({"ownerId":b.id,"requestId":"unbound","projectId":project,
        "agent":"fake","prompt":"hello","access":"read"});
    rejected(
        &a,
        START,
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
    rejected(&a, START, &start, StatusCode::CONFLICT, "untrusted").await;
    // An account and project can organize a conversation before this owner
    // trusts the folder. Requesting files later must recheck that trust.
    let mut restricted = start.clone();
    restricted["requestId"] = json!("no-access");
    restricted.as_object_mut().unwrap().remove("access");
    let chat = a.ok(START, restricted).await;
    let query = json!({"threadId":chat["threadId"]});
    let done = b
        .until("thread.read", query.clone(), |v| {
            v["thread"]["status"] == "completed"
        })
        .await;
    assert_eq!(done["thread"]["access"], "none");
    assert!(done["thread"]["path"].is_null());
    let follow = json!({"requestId":"ask-files","ownerId":b.id,"expectedHeadTurnId":chat["turnId"],
        "threadId":chat["threadId"],"prompt":"Read files","access":"read"});
    rejected(&a, FOLLOW, &follow, StatusCode::CONFLICT, "untrusted").await;
    let unchanged = b.ok("thread.read", query).await;
    assert_eq!(unchanged["thread"], done["thread"]);
    assert_eq!(unchanged["turns"], done["turns"]);
    // No project binding, privilege flag or arbitrary method can be smuggled.
    for field in [
        "path", "trusted", "method", "sender", "address", "grant", "clientId",
    ] {
        let mut malicious = start.clone();
        malicious["requestId"] = json!("malformed");
        malicious[field] = json!("project.bind");
        rejected(
            &a,
            START,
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
    let receipt = a.ok(START, start).await;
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

#[tokio::test]
async fn remote_denial_does_not_grant_other_operations() {
    let temp = tempdir().unwrap();
    let (a, b, project) = pair(temp.path()).await;
    let start = json!({"ownerId":a.id,"requestId":"question","projectId":project,
        "agent":"fake","prompt":"ask","access":"edit"});
    let ids = b.ok(START, start).await;
    let thread = &ids["threadId"];
    let live = b
        .until(LIST, json!({"ownerId":a.id,"threadId":thread}), |v| {
            v["pending"][0].is_object()
        })
        .await;
    let mut decision = json!({"ownerId":a.id,"requestId":"deny","threadId":thread,"turnId":ids["turnId"],"approvalId":live["pending"][0]["approvalId"],"decision":"deny"});
    assert_eq!(b.ok(ANSWER, decision.clone()).await["ok"], true);
    decision["decision"] = json!("allowOnce");
    rejected(
        &b,
        ANSWER,
        &decision,
        StatusCode::CONFLICT,
        "request_conflict",
    )
    .await;
    let done = a
        .until("thread.read", json!({"threadId":thread}), |v| {
            v["thread"]["status"] == "completed"
        })
        .await;
    let tools: Vec<_> = done["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "tool")
        .map(|i| i["output"].as_str().unwrap())
        .collect();
    assert_eq!(tools, ["denied"]);
    b.stop().await;
    a.stop().await;
}

#[tokio::test]
async fn paired_turns_accept_synced_inputs_only_for_their_project() {
    let temp = tempdir().unwrap();
    let (host, controller, project) = pair(temp.path()).await;
    controller
        .until("project.list", json!({}), |v| {
            v["projects"][0]["projectId"] == project
        })
        .await;
    let file = controller
        .ok(
            "attachment.upload",
            json!({
                "requestId":"file","projectId":project,"name":"note.txt",
                "mediaType":"text/plain","dataBase64":"SGVsbG8="
            }),
        )
        .await;
    let id = &file["attachmentId"];
    host.until("attachment.read", json!({"attachmentId":id}), |v| {
        v["attachment"] == file
    })
    .await;

    let start = json!({
        "ownerId":host.id,"requestId":"file-start","projectId":project,
        "agent":"fake","prompt":"Read","access":"read","attachmentIds":[id]
    });
    let first = controller.ok(START, start.clone()).await;
    assert_eq!(first, controller.ok(START, start.clone()).await);
    let read = json!({"threadId":first["threadId"]});
    host.until("thread.read", read.clone(), |v| {
        v["thread"]["status"] == "completed"
    })
    .await;

    // The owner must have the referenced file before accepting the turn.
    let mut missing = start.clone();
    missing["requestId"] = json!("missing");
    missing["attachmentIds"] = json!(["0".repeat(64)]);
    rejected(
        &controller,
        START,
        &missing,
        StatusCode::NOT_FOUND,
        "not_found",
    )
    .await;

    let path = temp.path().join("other");
    fs::create_dir(&path).unwrap();
    let other = host
        .ok(
            "project.register",
            json!({"requestId":"other","path":path,"trusted":true}),
        )
        .await;
    let mut cross = start;
    cross["requestId"] = json!("wrong-project");
    cross["projectId"] = other["projectId"].clone();
    rejected(
        &controller,
        START,
        &cross,
        StatusCode::FORBIDDEN,
        "forbidden",
    )
    .await;
    assert_eq!(
        host.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let follow = json!({
        "ownerId":host.id,"requestId":"file-follow","threadId":first["threadId"],
        "prompt":"Again","attachmentIds":[id]
    });
    let second = controller.ok(FOLLOW, follow.clone()).await;
    assert_eq!(second, controller.ok(FOLLOW, follow).await);
    let done = host
        .until("thread.read", read, |v| {
            v["thread"]["status"] == "completed"
        })
        .await;
    assert_eq!(done["turns"].as_array().unwrap().len(), 2);
    let items = done["entries"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    for [user, reply] in items.as_chunks::<2>().0 {
        assert_eq!(user["attachments"], json!([file]));
        assert!(
            reply["text"]
                .as_str()
                .unwrap()
                .ends_with("[Text attachment: note.txt]\nHello")
        );
    }
    controller.stop().await;
    host.stop().await;
}

#[tokio::test]
async fn paused_queue_is_an_owner_conflict_until_resolved_locally() {
    let temp = tempdir().unwrap();
    let (host, controller, project) = pair(temp.path()).await;
    let first = controller
        .ok(
            START,
            json!({
                "ownerId":host.id,"projectId":project,"requestId":"start",
                "agent":"fake","prompt":"wait"
            }),
        )
        .await;
    let id = &first["threadId"];
    let queued = host
        .ok(
            "queue.add",
            json!({
                "threadId":id,"turnId":first["turnId"],"requestId":"queued","prompt":"Later"
            }),
        )
        .await;
    controller
        .ok(
            STOP,
            json!({
                "ownerId":host.id,"requestId":"stop","threadId":id,"turnId":first["turnId"]
            }),
        )
        .await;
    host.until("queue.list", json!({"threadId":id}), |v| {
        v["pausedReason"] == "cancelled"
    })
    .await;
    let follow = json!({"ownerId":host.id,"requestId":"follow","threadId":id,"prompt":"Next"});
    rejected(
        &controller,
        FOLLOW,
        &follow,
        StatusCode::CONFLICT,
        "queue_paused",
    )
    .await;
    host.ok(
        "queue.remove",
        json!({"threadId":id,"requestId":"remove","queueId":queued["queueId"]}),
    )
    .await;
    let next = controller.ok(FOLLOW, follow.clone()).await;
    assert_eq!(controller.ok(FOLLOW, follow).await, next);
    let done = host
        .until("thread.read", json!({"threadId":id}), |v| {
            v["thread"]["status"] == "completed"
        })
        .await;
    assert_eq!(done["turns"].as_array().unwrap().len(), 2);
    assert_eq!(done["turns"][1]["turnId"], next["turnId"]);
    controller.stop().await;
    host.stop().await;
}

#[path = "remote/login.rs"]
mod login;
#[path = "remote/project.rs"]
mod project;
#[path = "remote/recovery.rs"]
mod recovery;
