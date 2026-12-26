//! Isolated turn lifecycle and credential boundary regression tests.
#[cfg(target_os = "macos")]
mod claude_replay;
mod live;
mod project;
mod recovery;

use super::{App, Outcome, Sink};
use crate::{Providers, uid};
use miso_protocol::{Status, Thread};
use miso_store::kinds;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

async fn offline(root: &Path) -> (crate::Runtime, Arc<App>, crate::Control) {
    let (runtime, _, control) = crate::open(
        &root.join("profile"),
        "isolated preparation test",
        Providers::default(),
        Some(([127, 0, 0, 1], 8765).into()),
        true,
    )
    .await
    .unwrap();
    (runtime, control.app(), control)
}

fn register(app: &Arc<App>, root: &Path) -> Value {
    let path = root.join("project");
    std::fs::create_dir(&path).unwrap();
    app.execute(
        app.owner,
        "project.register",
        json!({"requestId":"project","path":path,"trusted":true}),
    )
    .unwrap()["projectId"]
        .clone()
}

#[tokio::test]
async fn no_access_never_prepares_a_checkout_even_for_the_fake_agent() {
    use super::workspace::{Preparation, Workspace, prepare};
    use crate::api::owner_grant;
    use tokio_util::sync::CancellationToken;

    let temp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(temp.path()).await;
    let project = register(&app, temp.path());
    std::fs::remove_dir(temp.path().join("project")).unwrap();
    let cancel = CancellationToken::new();
    for selected in [None, Some(project)] {
        let mut input = json!({"requestId":uid(), "agent":"fake", "prompt":"ask"});
        if let Some(id) = selected {
            input["projectId"] = id;
        }
        let mut job = {
            let db = app.lock().unwrap();
            let tx = db.transaction().unwrap();
            let turn = app
                .turns(&db, &owner_grant())
                .start_thread(serde_json::from_value(input).unwrap())
                .unwrap();
            tx.commit().unwrap();
            turn.job
        };
        let sink = Sink::new(app.clone(), &job);
        assert!(matches!(
            prepare(&job, &sink, &cancel).await,
            Ok(Preparation::Ready(Workspace::Isolated))
        ));
        let mut demo = Box::pin(sink.clone().approve(json!({"kind":"demo"})));
        assert!(futures_util::poll!(&mut demo).is_pending());
        {
            let db = app.lock().unwrap();
            let (thread, _) = sink.current(&db).unwrap();
            let pending = crate::threads::pending(&db, &thread).unwrap().unwrap();
            assert_eq!(pending.cwd, "No project access");
        }
        drop(demo);
        // Even an erroneous caller supplying a stale path cannot trigger
        // a baseline, a worktree or an operation relative to the server.
        job.folder = temp.path().to_owned();
        assert!(prepare(&job, &sink, &cancel).await.is_err());
    }
    control.shutdown().await;
}

#[tokio::test(flavor = "current_thread")]
async fn withdrawing_an_answered_approval_preserves_the_next_request() {
    let temp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(temp.path()).await;
    let project = register(&app, temp.path());
    let call = |name, params| app.execute(app.owner, name, params).unwrap();
    let start = call(
        "thread.start",
        json!({"requestId":"start","agent":"fake","projectId":project,"prompt":"wait"}),
    );
    let id = start["threadId"].as_str().unwrap();
    let sink = Sink {
        client_id: "owner".into(),
        provider: super::Provider::Fake,
        app: app.clone(),
        thread: app.lock().unwrap().get(kinds::THREAD, id).unwrap(),
        folder: Default::default(),
    };
    let pending = || {
        let snapshot = call("thread.read", json!({"threadId":id}));
        snapshot["pending"][0]["approvalId"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let reply = |approval_id: &str, decision: &str| {
        call(
            "approval.respond",
            json!({
                "requestId":approval_id,"approvalId":approval_id,"threadId":id,
                "turnId":start["turnId"],"decision":decision
            }),
        );
    };

    // Poll by hand before the worker can run. A provider can withdraw an
    // old request after the owner responded but before it consumed the reply.
    let mut first = Box::pin(sink.clone().approve(json!({"kind":"first"})));
    assert!(futures_util::poll!(&mut first).is_pending());
    reply(&pending(), "allowOnce");
    let mut second = Box::pin(sink.clone().approve(json!({"kind":"second"})));
    assert!(futures_util::poll!(&mut second).is_pending());
    let second_id = pending();
    drop(first);

    assert_eq!(pending(), second_id);
    let decision = app
        .lock()
        .unwrap()
        .local(kinds::DECISION, &sink.thread.turn_id)
        .unwrap();
    assert_eq!(decision, None);
    reply(&second_id, "deny");
    assert!(matches!(
        futures_util::poll!(&mut second),
        std::task::Poll::Ready(Ok(false))
    ));
    control.shutdown().await;
}

#[tokio::test(flavor = "current_thread")]
async fn shutdown_before_preparation_interrupts_and_preserves_the_queue() {
    let temp = tempfile::tempdir().unwrap();
    let (runtime, app, control) = offline(temp.path()).await;
    let project = register(&app, temp.path());
    let call = |name, params| app.execute(app.owner, name, params).unwrap();
    // No await until shutdown. The worker cannot have polled prepare yet.
    let first = call(
        "thread.start",
        json!({
            "requestId":"start","agent":"fake","projectId":project,"prompt":"ask"
        }),
    );
    let id = &first["threadId"];
    let queued = call(
        "queue.add",
        json!({
            "requestId":"next","threadId":id,"turnId":first["turnId"],"prompt":"later"
        }),
    );
    control.shutdown().await;
    drop((runtime, app));

    let (_runtime, app, _control) = offline(temp.path()).await;
    let read = |name| {
        app.execute(app.owner, name, json!({"threadId":id}))
            .unwrap()
    };
    let snapshot = read("thread.read");
    assert_eq!(snapshot["turns"][0]["status"], "interrupted");
    assert!(snapshot["turns"][0]["error"].is_null());
    assert_eq!(snapshot["entries"].as_array().unwrap().len(), 1);
    let queue = read("queue.list");
    assert_eq!(queue["pausedReason"], "interrupted");
    assert_eq!(queue["items"][0]["queueId"], queued["queueId"]);
}

#[tokio::test(flavor = "current_thread")]
async fn cancellation_during_setup_keeps_the_completed_worktree_identity() {
    let temp = tempfile::tempdir().unwrap();
    let (runtime, app, control) = offline(temp.path()).await;
    let project = register(&app, temp.path());
    let call = |name, params| app.execute(app.owner, name, params).unwrap();
    let start = call(
        "thread.start",
        json!({
            "requestId":"start","agent":"fake","projectId":project,"prompt":"ask",
            "access":"edit","location":{"kind":"newWorktree","base":"HEAD"}
        }),
    );
    let id = start["threadId"].as_str().unwrap();
    let sink = {
        let db = app.lock().unwrap();
        Sink {
            client_id: "owner".into(),
            provider: super::Provider::Fake,
            app: app.clone(),
            thread: db.get(kinds::THREAD, id).unwrap(),
            folder: db.profile().join("worktrees").join(id),
        }
    };
    // Model a successful blocking worktree creation returning just after
    // cancellation. No Git process or provider is needed for this race.
    std::fs::create_dir_all(&sink.folder).unwrap();
    call(
        "turn.cancel",
        json!({
            "requestId":"stop","threadId":id,"turnId":start["turnId"]
        }),
    );
    // A second setup waiting for the profile lock must now skip Git,
    // even if it has not yet observed its cancellation token.
    assert!(
        sink.worktree_source(temp.path().join("project"))
            .unwrap()
            .is_none()
    );
    let sha = "a".repeat(40);
    let mut stale = sink.clone();
    stale.thread.turn_id = uid();
    assert!(stale.worktree_ready("b".repeat(40)).is_err());
    drop(stale);
    sink.worktree_ready(sha.clone()).unwrap();
    assert!(sink.worktree_ready("b".repeat(40)).is_err());
    assert!(sink.change(|_, _, _| Ok(())).is_err());
    assert_eq!(
        call("thread.read", json!({"threadId":id}))["thread"]["status"],
        "stopping"
    );
    control.shutdown().await;
    assert!(sink.worktree_ready("b".repeat(40)).is_err());
    let folder = sink.folder.clone();
    drop((sink, runtime, app));

    let (_runtime, app, _control) = offline(temp.path()).await;
    let list = app
        .execute(app.owner, "worktree.list", json!({"projectId":project}))
        .unwrap();
    assert_eq!(list["worktrees"][0]["threadId"], id);
    assert_eq!(list["worktrees"][0]["baseCommit"], sha);
    // The synthetic folder has no Git metadata. Listing it must not
    // authorize removal without the independent cleanup checks.
    assert!(list["worktrees"][0]["expectedState"].is_null());
    let db = app.lock().unwrap();
    let thread: Thread = db.get(kinds::THREAD, id).unwrap();
    assert!(thread.status == Status::Cancelled);
    assert_eq!(thread.base_commit.as_ref(), Some(&sha));
    let (root, _) =
        crate::projects::checkout::root(&db, thread.project_id.as_deref().unwrap()).unwrap();
    assert_eq!(
        crate::projects::checkout::current(&db, &thread, &root).unwrap(),
        folder
    );
}
