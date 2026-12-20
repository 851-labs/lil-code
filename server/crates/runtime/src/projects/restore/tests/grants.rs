//! Two accounts share a trusted project. The client may target only one.
use super::{git, profile, repository, wait_for};
use crate::{App, Kind, Runtime};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc};

struct Shared {
    project: Value,
    allowed: Value,
    other: Value,
    token: String,
}

async fn denied(runtime: &Runtime, token: &str, method: &str, params: Value) {
    let error = runtime.call(token, method, params).await.unwrap_err();
    assert_eq!(error.kind, Kind::Forbidden, "{method}");
}

fn shared(app: &Arc<App>, root: &Path) -> Shared {
    let call = |method, params| app.execute(app.owner, method, params).unwrap();
    let project = call(
        "project.register",
        json!({"requestId":"add","path":root,"trusted":true}),
    )["projectId"]
        .clone();
    let account = |name: &str| {
        call(
            "account.save",
            json!({"requestId":name,"agent":"fake","auth":"none","name":name}),
        )["accountId"]
            .clone()
    };
    let allowed = account("allowed");
    let other = account("other");
    let grant = call(
        "client.issue",
        json!({
            "requestId":"client","projectId":project,"accountId":allowed,
            "scopes":["run","git","terminal"],"allowHostShell":true
        }),
    );
    Shared {
        project,
        allowed,
        other,
        token: grant["token"].as_str().unwrap().to_owned(),
    }
}

#[tokio::test]
async fn account_scoped_worktrees_restrict_listing_cleanup_and_terminal_origins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = repository(tmp.path());
    fs::write(root.join("first.txt"), "baseline").unwrap();
    git(&root, &["add", "--", "first.txt"]);
    git(&root, &["commit", "-qm", "fixture"]);
    let (runtime, app, control) = profile(tmp.path()).await;
    let Shared {
        project,
        allowed,
        other,
        token,
    } = shared(&app, &root);
    let call = |method, params| app.execute(app.owner, method, params).unwrap();
    let start = |account: &Value| {
        call(
            "thread.start",
            json!({
                "requestId":account,"projectId":project,"accountId":account,"access":"read","prompt":"hello",
                "location":{"kind":"newWorktree","base":"HEAD"}
            }),
        )
    };
    let mine = start(&allowed);
    let hidden = start(&other);
    for turn in [&mine, &hidden] {
        wait_for(&app, &turn["threadId"], "completed").await;
    }
    let query = json!({"projectId":project});
    let list = runtime
        .call(&token, "worktree.list", query.clone())
        .await
        .unwrap();
    assert_eq!(list["worktrees"].as_array().unwrap().len(), 1);
    assert_eq!(list["worktrees"][0]["threadId"], mine["threadId"]);
    assert_eq!(
        list["worktrees"][0]["affectedThreadIds"],
        json!([mine["threadId"]])
    );
    let target = json!({"projectId":project,"threadId":hidden["threadId"]});
    let filtered = runtime
        .call(&token, "worktree.list", target.clone())
        .await
        .unwrap();
    assert_eq!(filtered["worktrees"], json!([]));
    denied(&runtime, &token, "git.status", target.clone()).await;
    let mut terminal = target.clone();
    terminal["requestId"] = json!("open");
    denied(&runtime, &token, "terminal.open", terminal).await;

    // A project-only client can still review both trees and use the same
    // removal request that the account-limited client cannot authorize.
    let broad = call(
        "client.issue",
        json!({"requestId":"broad","projectId":project,"scopes":["git"]}),
    );
    let broad = broad["token"].as_str().unwrap();
    let all = runtime.call(broad, "worktree.list", query).await.unwrap();
    let trees = all["worktrees"].as_array().unwrap();
    assert_eq!(trees.len(), 2);
    let tree = trees
        .iter()
        .find(|t| t["threadId"] == hidden["threadId"])
        .unwrap();
    let mut remove = target;
    remove["requestId"] = json!("remove");
    remove["expectedState"] = tree["expectedState"].clone();
    denied(&runtime, &token, "worktree.remove", remove.clone()).await;
    assert_eq!(
        runtime
            .call(broad, "worktree.remove", remove)
            .await
            .unwrap()["ok"],
        true
    );
    let open = json!({"requestId":"mine","projectId":project,"threadId":mine["threadId"]});
    let session = runtime.call(&token, "terminal.open", open).await.unwrap();
    let list = runtime
        .call(&token, "terminal.list", json!({}))
        .await
        .unwrap();
    assert_eq!(list["terminals"][0]["threadId"], mine["threadId"]);
    let close = json!({"requestId":"close","terminalId":session["terminalId"]});
    runtime.call(&token, "terminal.close", close).await.unwrap();
    control.shutdown().await;
}

#[tokio::test]
async fn an_account_grant_cannot_preview_or_apply_another_accounts_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let root = repository(tmp.path());
    let (runtime, app, control) = profile(tmp.path()).await;
    let Shared {
        project,
        other,
        token,
        ..
    } = shared(&app, &root);
    let call = |method, params| app.execute(app.owner, method, params).unwrap();
    let edit = call(
        "thread.start",
        json!({
            "requestId":"edit","projectId":project,"accountId":other,"access":"edit","prompt":"ask"
        }),
    );
    let thread = &edit["threadId"];
    wait_for(&app, thread, "waiting").await;
    let file = root.join("created.txt");
    fs::write(&file, "reviewed").unwrap();
    call(
        "turn.cancel",
        json!({"requestId":"cancel","threadId":thread,"turnId":edit["turnId"]}),
    );
    wait_for(&app, thread, "cancelled").await;
    let mut request = json!({
        "projectId":project,"threadId":thread,"turnId":edit["turnId"],"path":"created.txt"
    });
    let plan = call("changes.preview", request.clone());
    denied(&runtime, &token, "changes.preview", request.clone()).await;
    request["requestId"] = json!("undo");
    request["expectedState"] = plan["expectedState"].clone();
    denied(&runtime, &token, "changes.restore", request.clone()).await;
    assert_eq!(fs::read_to_string(&file).unwrap(), "reviewed");
    assert_eq!(call("changes.restore", request)["ok"], true);
    assert!(!file.exists());
    control.shutdown().await;
}
