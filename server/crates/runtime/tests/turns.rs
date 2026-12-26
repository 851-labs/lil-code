//! Public in-process calls with an encrypted profile and no HTTP listener.
#![forbid(unsafe_code)]

#[path = "turns/changes.rs"]
mod changes;
#[path = "turns/organization.rs"]
mod organization;

use miso_runtime::{Changes, Control, Kind, Runtime, open};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(10);

async fn offline(root: &Path) -> (Runtime, String, Control) {
    open(
        &root.join("profile"),
        "isolated runtime test",
        Default::default(),
        Some(([127, 0, 0, 1], 8765).into()),
        true,
    )
    .await
    .unwrap()
}

async fn register(runtime: &Runtime, owner: &str, project: &Path, trusted: bool) -> Value {
    std::fs::create_dir(project).unwrap();
    runtime
        .call(
            owner,
            "project.register",
            json!({"requestId":"register","path":project,"trusted":trusted}),
        )
        .await
        .unwrap()
}

async fn follow(runtime: &Runtime, token: &str) -> Changes {
    let view = runtime
        .call(token, "workspace.read", json!({}))
        .await
        .unwrap();
    runtime
        .changes(token, view["cursor"].as_str().unwrap())
        .await
        .unwrap()
}

async fn next_thread(events: &mut Changes) -> Value {
    let frame = timeout(LIMIT, events.next()).await.unwrap().unwrap();
    assert_eq!(frame.name, "thread");
    let event: Value = serde_json::from_str(&frame.data).unwrap();
    event["thread"].clone()
}

async fn until(
    runtime: &Runtime,
    token: &str,
    changes: &mut Changes,
    receipt: &Value,
    state: &str,
) -> Value {
    let read = json!({"threadId":receipt["threadId"]});
    timeout(LIMIT, async {
        loop {
            let snapshot = runtime
                .call(token, "thread.read", read.clone())
                .await
                .unwrap();
            assert_eq!(snapshot["thread"]["turnId"], receipt["turnId"]);
            if snapshot["thread"]["status"] == state {
                return snapshot;
            }
            changes.next().await.expect("subscription closed early");
        }
    })
    .await
    .expect("missing turn transition")
}

#[tokio::test]
async fn a_turn_and_its_approval_survive_retries_and_a_profile_reopen() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let (runtime, owner, control) = offline(root.path()).await;
    let registered = register(&runtime, &owner, &project, true).await;
    let mut events = follow(&runtime, &owner).await;
    let request = json!({
        "requestId":"start","projectId":registered["projectId"],
        "agent":"fake","prompt":"ask","access":"edit"
    });
    let receipt = runtime
        .call(&owner, "thread.start", request.clone())
        .await
        .unwrap();
    let thread = next_thread(&mut events).await;
    assert_eq!(thread["projectId"], registered["projectId"]);
    assert_eq!(thread["threadId"], receipt["threadId"]);
    let pending = until(&runtime, &owner, &mut events, &receipt, "waiting").await;
    let decision = json!({
        "requestId":"respond","threadId":receipt["threadId"],"turnId":receipt["turnId"],
        "approvalId":pending["pending"][0]["approvalId"],"decision":"deny"
    });
    // A different encoding of the enum must neither approve the action nor
    // consume the request ID needed for a valid decision.
    let mut malformed = decision.clone();
    malformed["decision"] = json!({"allowOnce": null});
    let error = runtime
        .call(&owner, "approval.respond", malformed)
        .await
        .unwrap_err();
    assert_eq!(error.kind, Kind::Invalid);
    let still_waiting = until(&runtime, &owner, &mut events, &receipt, "waiting").await;
    assert_eq!(still_waiting["pending"], pending["pending"]);
    let respond = || runtime.call(&owner, "approval.respond", decision.clone());
    let result = respond().await.unwrap();
    assert_eq!(respond().await.unwrap(), result);
    let done = until(&runtime, &owner, &mut events, &receipt, "completed").await;
    assert_eq!(done["pending"], json!([]));
    assert_eq!(done["entries"][1]["output"], "denied");
    control.shutdown().await;
    drop(runtime);

    // Holding a subscription must not keep a profile locked or let an old token back in.
    let (reopened, fresh, control) = offline(root.path()).await;
    assert!(timeout(LIMIT, events.next()).await.unwrap().is_none());
    assert_eq!(
        reopened
            .call(&owner, "server.hello", json!({}))
            .await
            .unwrap_err()
            .kind,
        Kind::Unauthorized
    );
    assert_eq!(
        reopened
            .call(&fresh, "thread.start", request)
            .await
            .unwrap(),
        receipt
    );
    let history = reopened
        .call(
            &fresh,
            "thread.read",
            json!({"threadId":receipt["threadId"]}),
        )
        .await
        .unwrap();
    assert_eq!(history["entries"], done["entries"]);
    assert_eq!(history["turns"], done["turns"]);
    control.shutdown().await;
}

#[tokio::test]
async fn project_grants_cannot_see_or_control_unassigned_conversations() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let project = root.path().join("project");
    let registered = register(&runtime, &owner, &project, false).await;
    let project_id = &registered["projectId"];
    let client = runtime
        .call(
            &owner,
            "client.issue",
            json!({"requestId":"grant","scopes":["read","run","approve"],"projectId":project_id}),
        )
        .await
        .unwrap();
    let token = client["token"].as_str().unwrap();
    let mut scoped = follow(&runtime, token).await;
    let mut events = follow(&runtime, &owner).await;
    let start = json!({"requestId":"chat","agent":"fake","prompt":"hello"});
    let receipt = runtime
        .call(&owner, "thread.start", start.clone())
        .await
        .unwrap();
    assert!(next_thread(&mut events).await["projectId"].is_null());
    let done = until(&runtime, &owner, &mut events, &receipt, "completed").await;
    let thread = &done["thread"];
    assert_eq!(thread.get("projectId"), Some(&Value::Null));
    assert_eq!(thread.get("path"), Some(&Value::Null));
    assert_eq!(thread["access"], "none");
    let id = &receipt["threadId"];
    let pin = json!({"requestId":"pin","threadId":id,"pinned":true});
    runtime
        .call(&owner, "thread.update", pin.clone())
        .await
        .unwrap();
    for (method, params) in [
        ("thread.start", start),
        ("thread.read", json!({"threadId":id})),
        ("thread.update", pin),
        ("changes.diff", json!({"threadId":id})),
        (
            "turn.start",
            json!({"requestId":"follow","threadId":id,"prompt":"again"}),
        ),
        (
            "turn.cancel",
            json!({"requestId":"cancel","threadId":id,"turnId":receipt["turnId"]}),
        ),
        (
            "approval.respond",
            json!({
                "requestId":"respond","threadId":id,"turnId":receipt["turnId"],
                "approvalId":"a1","decision":"deny"
            }),
        ),
    ] {
        assert_eq!(
            runtime.call(token, method, params).await.unwrap_err().kind,
            Kind::Forbidden,
            "{method}"
        );
    }
    for (reader, filter) in [
        (token, json!({})),
        (owner.as_str(), json!({"projectId":project_id})),
    ] {
        let list = runtime.call(reader, "thread.list", filter).await.unwrap();
        assert_eq!(list["threads"], json!([]));
    }
    let list = runtime
        .call(&owner, "thread.list", json!({}))
        .await
        .unwrap();
    assert_eq!(list["threads"][0]["threadId"], *id);
    assert_eq!(list["threads"][0]["pinned"], true);

    // A conversation assigned to this untrusted project needs no file access.
    // Its thread change must be the first one visible to the restricted reader.
    let assigned = runtime
        .call(
            token,
            "thread.start",
            json!({
                "requestId":"chat","projectId":project_id,"agent":"fake","prompt":"hello"
            }),
        )
        .await
        .unwrap();
    let first = next_thread(&mut scoped).await;
    assert_eq!(first["projectId"], *project_id);
    assert_eq!(first["threadId"], assigned["threadId"]);
    let visible = until(&runtime, token, &mut scoped, &assigned, "completed").await;
    assert_eq!(visible["thread"]["access"], "none");
    assert_eq!(visible["thread"].get("path"), Some(&Value::Null));
    let list = runtime.call(token, "thread.list", json!({})).await.unwrap();
    assert_eq!(list["threads"], json!([visible["thread"]]));
    control.shutdown().await;
}

#[tokio::test]
async fn account_only_grants_cannot_reveal_projects_settings_or_files() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let folder = root.path().join("project");
    let project = register(&runtime, &owner, &folder, true).await;
    std::fs::write(folder.join("sample.txt"), "private").unwrap();
    let account = fake_account(&runtime, &owner, "a").await;
    let mut issue = json!({"requestId":"grant","accountId":account,"scopes":["read","run"]});
    for scopes in [
        json!(["approve"]),
        json!(["organize"]),
        json!(["run", "organize"]),
        json!(["read", "approve"]),
        json!(["read", "organize", "approve"]),
        json!(["read", "run", "fileRead"]),
        json!(["run", "git"]),
    ] {
        issue["scopes"] = scopes;
        let error = runtime
            .call(&owner, "client.issue", issue.clone())
            .await
            .unwrap_err();
        assert_eq!(error.kind, Kind::Invalid);
    }
    issue["scopes"] = json!(["read", "run"]);
    let grant = runtime.call(&owner, "client.issue", issue).await.unwrap();
    let token = grant["token"].as_str().unwrap();
    let current = runtime
        .call(token, "client.current", json!({}))
        .await
        .unwrap();
    assert_eq!(current["accountId"], account);
    assert_eq!(current.get("projectId"), Some(&Value::Null));
    let projects = runtime
        .call(token, "project.list", json!({}))
        .await
        .unwrap();
    assert_eq!(projects["projects"], json!([]));
    for (method, params) in [
        ("account.list", json!({})),
        ("preferences.read", json!({})),
        (
            "file.read",
            json!({"projectId":project["projectId"],"path":"sample.txt"}),
        ),
        (
            "thread.start",
            json!({"requestId":"anonymous","agent":"fake","prompt":"hello"}),
        ),
    ] {
        assert_eq!(
            runtime.call(token, method, params).await.unwrap_err().kind,
            Kind::Forbidden,
            "{method}"
        );
    }
    control.shutdown().await;
}

async fn fake_account(runtime: &Runtime, owner: &str, name: &str) -> Value {
    let saved = runtime
        .call(
            owner,
            "account.save",
            json!({"requestId":name,"name":name,"agent":"fake","auth":"none"}),
        )
        .await
        .unwrap();
    saved["accountId"].clone()
}

struct Conversation {
    token: String,
    start: Value,
    receipt: Value,
}

// Two accounts, each with a folderless conversation and a read-only
// conversation in the same checkout. Each grant should cover one thread.
async fn scoped_conversations(
    runtime: &Runtime,
    owner: &str,
    project_id: &Value,
) -> Vec<Conversation> {
    let a = fake_account(runtime, owner, "a").await;
    let b = fake_account(runtime, owner, "b").await;
    let mut chats = Vec::new();
    for account in [&a, &b] {
        for project in [None, Some(project_id)] {
            let mut issue = json!({
                "requestId":format!("grant-{}", chats.len()),
                "accountId":account,"scopes":["read","run","organize"]
            });
            let mut start = json!({"requestId":"chat","accountId":account,"prompt":"hello"});
            if let Some(id) = project {
                issue["projectId"] = id.clone();
                issue["scopes"] = json!(["read", "run", "organize", "fileRead"]);
                start["projectId"] = id.clone();
                start["access"] = json!("read");
            }
            let grant = runtime.call(owner, "client.issue", issue).await.unwrap();
            let token = grant["token"].as_str().unwrap().to_owned();
            let mut events = follow(runtime, &token).await;
            let receipt = runtime
                .call(&token, "thread.start", start.clone())
                .await
                .unwrap();
            let done = until(runtime, &token, &mut events, &receipt, "completed").await;
            assert_eq!(done["thread"]["accountId"], *account);
            assert_eq!(done["thread"]["projectId"], start["projectId"]);
            chats.push(Conversation {
                token,
                start,
                receipt,
            });
        }
    }
    chats
}

#[tokio::test]
async fn file_reads_by_thread_require_the_matching_account_even_in_a_shared_project() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let folder = root.path().join("project");
    let project = register(&runtime, &owner, &folder, true).await;
    std::fs::write(folder.join("sample.txt"), "example").unwrap();
    let chats = scoped_conversations(&runtime, &owner, &project["projectId"]).await;
    let readers: Vec<_> = chats
        .iter()
        .filter(|chat| chat.start["projectId"].is_string())
        .collect();
    assert_eq!(readers.len(), 2);
    for reader in &readers {
        for target in &readers {
            let file = json!({"projectId":project["projectId"],
                "threadId":target.receipt["threadId"],"path":"sample.txt"});
            let result = runtime.call(&reader.token, "file.read", file).await;
            if reader.start["accountId"] == target.start["accountId"] {
                assert_eq!(result.unwrap()["text"], "example");
            } else {
                assert_eq!(result.unwrap_err().kind, Kind::Forbidden);
            }
        }
    }
    control.shutdown().await;
}

async fn assert_sidebar_is_read_only(runtime: &Runtime, token: &str, chat: &Conversation) {
    let account = &chat.start["accountId"];
    let project = &chat.start["projectId"];
    let id = &chat.receipt["threadId"];
    for (method, params) in [
        ("account.list", json!({})),
        ("preferences.read", json!({})),
        ("agent.inspect", json!({"agent":"fake","accountId":account})),
        ("thread.start", chat.start.clone()),
        (
            "turn.start",
            json!({"requestId":"follow","threadId":id,"prompt":"hello"}),
        ),
        (
            "thread.update",
            json!({"requestId":"pin","threadId":id,"pinned":true}),
        ),
        (
            "turn.cancel",
            json!({"requestId":"stop","threadId":id,"turnId":chat.receipt["turnId"]}),
        ),
        (
            "approval.respond",
            json!({"requestId":"deny","threadId":id,"turnId":chat.receipt["turnId"],"approvalId":"a","decision":"deny"}),
        ),
        (
            "file.read",
            json!({"projectId":project,"threadId":id,"path":"sample.txt"}),
        ),
    ] {
        assert_eq!(
            runtime.call(token, method, params).await.unwrap_err().kind,
            Kind::Forbidden,
            "{method}"
        );
    }
}

#[tokio::test]
async fn sidebar_readers_can_select_an_account_without_execution_authority() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let project = register(&runtime, &owner, &root.path().join("project"), true).await;
    let chats = scoped_conversations(&runtime, &owner, &project["projectId"]).await;
    for (index, chat) in chats.iter().enumerate() {
        let account = &chat.start["accountId"];
        let project = &chat.start["projectId"];
        let id = &chat.receipt["threadId"];
        let mut issue = json!({
            "requestId":format!("sidebar-{index}"),"accountId":account,"scopes":["read"]
        });
        if !project.is_null() {
            issue["projectId"] = project.clone();
        }
        let grant = runtime.call(&owner, "client.issue", issue).await.unwrap();
        let token = grant["token"].as_str().unwrap();
        let current = runtime
            .call(token, "client.current", json!({}))
            .await
            .unwrap();
        assert_eq!(current["scopes"], json!(["read"]));
        assert_eq!(current["accountId"], *account);
        assert_eq!(current["projectId"], *project);

        let list = runtime.call(token, "thread.list", json!({})).await.unwrap();
        assert_eq!(list["threads"].as_array().unwrap().len(), 1);
        assert_eq!(list["threads"][0]["threadId"], *id);
        for other in &chats {
            let target = &other.receipt["threadId"];
            let result = runtime
                .call(token, "thread.read", json!({"threadId":target}))
                .await;
            if target == id {
                assert_eq!(result.unwrap()["thread"], list["threads"][0]);
            } else {
                assert_eq!(result.unwrap_err().kind, Kind::Forbidden);
            }
        }
        assert_sidebar_is_read_only(&runtime, token, chat).await;

        let mut events = follow(&runtime, token).await;
        let other = chats
            .iter()
            .find(|candidate| {
                candidate.start["projectId"] == *project && candidate.start["accountId"] != *account
            })
            .unwrap();
        for (target, archive) in [(other, false), (chat, true)] {
            runtime
                .call(
                    &owner,
                    "thread.update",
                    json!({
                        "requestId":format!("archive-{index}-{archive}"),
                        "threadId":target.receipt["threadId"],"archived":archive
                    }),
                )
                .await
                .unwrap();
        }
        let changed = next_thread(&mut events).await;
        assert_eq!(changed["projectId"], *project);
        assert_eq!(changed["threadId"], *id);
        assert_eq!(changed["archived"], true);
        assert!(
            timeout(Duration::from_millis(50), events.next())
                .await
                .is_err()
        );
        let visible = runtime.call(token, "thread.list", json!({})).await.unwrap();
        assert_eq!(visible["threads"], json!([]));
        let all = runtime
            .call(token, "thread.list", json!({"includeArchived":true}))
            .await
            .unwrap();
        assert_eq!(all["threads"].as_array().unwrap().len(), 1);
        assert_eq!(all["threads"][0]["threadId"], *id);
        runtime
            .call(
                &owner,
                "client.revoke",
                json!({
                    "requestId":format!("revoke-{index}"),"clientId":grant["clientId"]
                }),
            )
            .await
            .unwrap();
        assert!(timeout(LIMIT, events.next()).await.unwrap().is_none());
        assert_eq!(
            runtime
                .call(token, "thread.list", json!({}))
                .await
                .unwrap_err()
                .kind,
            Kind::Unauthorized
        );
    }
    control.shutdown().await;
}

#[tokio::test]
async fn account_grants_match_both_account_and_project_for_reads_runs_and_events() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let project = register(&runtime, &owner, &root.path().join("project"), true).await;
    let chats = scoped_conversations(&runtime, &owner, &project["projectId"]).await;
    // All four writes commit before polling. Only the matching thread
    // may be sent, even for two accounts in the same project.
    let mut subscriptions = Vec::new();
    for chat in &chats {
        subscriptions.push(follow(&runtime, &chat.token).await);
    }
    for chat in &chats {
        let pin = json!({"requestId":"pin","threadId":chat.receipt["threadId"],"pinned":true});
        runtime
            .call(&chat.token, "thread.update", pin)
            .await
            .unwrap();
    }
    for (chat, mut events) in chats.iter().zip(subscriptions) {
        let token = &chat.token;
        let list = runtime.call(token, "thread.list", json!({})).await.unwrap();
        let threads = list["threads"].as_array().unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0]["threadId"], chat.receipt["threadId"]);

        for other in &chats {
            let id = &other.receipt["threadId"];
            if id == &chat.receipt["threadId"] {
                continue;
            }
            let mut start = other.start.clone();
            start["requestId"] = json!("other");
            for (method, params) in [
                ("thread.start", start),
                ("thread.read", json!({"threadId":id})),
                (
                    "thread.update",
                    json!({"requestId":"other","threadId":id,"archived":true}),
                ),
                (
                    "turn.start",
                    json!({"requestId":"other","threadId":id,"prompt":"again"}),
                ),
            ] {
                assert_eq!(
                    runtime.call(token, method, params).await.unwrap_err().kind,
                    Kind::Forbidden,
                    "{method}"
                );
            }
        }
        assert_eq!(next_thread(&mut events).await, threads[0]);
        assert!(
            timeout(Duration::from_millis(100), events.next())
                .await
                .is_err()
        );
    }

    control.shutdown().await;
}

#[tokio::test]
async fn only_the_matching_account_and_project_can_cancel_a_live_turn() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let project = register(&runtime, &owner, &root.path().join("project"), true).await;
    let chats = scoped_conversations(&runtime, &owner, &project["projectId"]).await;
    for chat in &chats {
        let mut events = follow(&runtime, &chat.token).await;
        let live = runtime
            .call(
                &chat.token,
                "turn.start",
                json!({
                    "requestId":"wait","threadId":chat.receipt["threadId"],"prompt":"wait"
                }),
            )
            .await
            .unwrap();
        let cancel =
            json!({"requestId":live["turnId"],"threadId":live["threadId"],"turnId":live["turnId"]});
        for other in &chats {
            if chat.token != other.token {
                let error = runtime
                    .call(&other.token, "turn.cancel", cancel.clone())
                    .await
                    .unwrap_err();
                assert_eq!(error.kind, Kind::Forbidden);
            }
        }
        runtime
            .call(&chat.token, "turn.cancel", cancel)
            .await
            .unwrap();
        until(&runtime, &chat.token, &mut events, &live, "cancelled").await;
    }
    control.shutdown().await;
}

#[tokio::test]
async fn dropping_project_access_hides_the_checkout_but_preserves_turn_permissions() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let (runtime, owner, control) = offline(root.path()).await;
    let registered = register(&runtime, &owner, &project, true).await;
    let mut events = follow(&runtime, &owner).await;
    let first = runtime
        .call(
            &owner,
            "thread.start",
            json!({
                "requestId":"start","projectId":registered["projectId"],
                "agent":"fake","prompt":"hello","access":"read"
            }),
        )
        .await
        .unwrap();
    let before = until(&runtime, &owner, &mut events, &first, "completed").await;
    assert_eq!(
        before["thread"]["path"],
        json!(project.canonicalize().unwrap())
    );
    let second = runtime
        .call(
            &owner,
            "turn.start",
            json!({
                "requestId":"follow","threadId":first["threadId"],
                "expectedHeadTurnId":first["turnId"],"prompt":"again","access":"none"
            }),
        )
        .await
        .unwrap();
    let after = until(&runtime, &owner, &mut events, &second, "completed").await;
    let list = runtime
        .call(&owner, "thread.list", json!({}))
        .await
        .unwrap();
    for thread in [&after["thread"], &list["threads"][0]] {
        assert_eq!(thread["projectId"], registered["projectId"]);
        assert_eq!(thread["access"], "none");
        assert_eq!(thread.get("path"), Some(&Value::Null));
    }
    assert_eq!(after["turns"][0]["access"], "read");
    assert_eq!(after["turns"][1]["access"], "none");
    control.shutdown().await;
}

#[tokio::test]
async fn revocation_hides_changes_that_were_queued_while_the_reader_was_idle() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let issue = runtime
        .call(
            &owner,
            "client.issue",
            json!({"requestId":"issue","scopes":["read"]}),
        )
        .await
        .unwrap();
    let reader = issue["token"].as_str().unwrap();
    let workspace = runtime
        .call(reader, "workspace.read", json!({}))
        .await
        .unwrap();
    let mut replay = runtime
        .changes(reader, workspace["cursor"].as_str().unwrap())
        .await
        .unwrap();
    runtime
        .call(
            &owner,
            "section.create",
            json!({"requestId":"private","name":"Hidden"}),
        )
        .await
        .unwrap();
    runtime
        .call(
            &owner,
            "preferences.set",
            json!({"requestId":"write","key":"theme","value":"dark"}),
        )
        .await
        .unwrap();
    runtime
        .call(
            &owner,
            "client.revoke",
            json!({"requestId":"revoke","clientId":issue["clientId"]}),
        )
        .await
        .unwrap();
    assert!(timeout(LIMIT, replay.next()).await.unwrap().is_none());
    assert!(
        matches!(runtime.changes(reader, workspace["cursor"].as_str().unwrap()).await, Err(e) if e.kind==Kind::Unauthorized)
    );
    control.shutdown().await;
}
