//! Isolated turn lifecycle and credential boundary regression tests.

mod recovery;
use super::{
    App, Event, Filter, Interrupted, Outcome, Providers, Sink,
    redaction::{MetadataGuard, contains_key, protect_patch},
};
use crate::uid;
use lil_code_protocol::{FileChange, Patch, Status, Thread};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

#[test]
fn provider_errors_only_publish_known_status_codes() {
    for code in [
        "reauth_required",
        "resume_unavailable",
        "model_unavailable",
        "sandbox_unavailable",
        "usage_limit",
        "rate_limited",
        "timeout",
    ] {
        assert_eq!(
            Outcome::provider_error(anyhow::anyhow!(code)),
            Outcome::Failed(code)
        );
    }
    assert_eq!(
        Outcome::provider_error(anyhow::anyhow!("reauth_required: private provider details")),
        Outcome::Failed("worker_failed")
    );
    assert_eq!(
        Outcome::provider_error(anyhow::Error::new(Interrupted).context("private context")),
        Outcome::Interrupted
    );
}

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
        app: app.clone(),
        thread: app.lock().unwrap().get("thread", id).unwrap(),
        folder: temp.path().join("project"),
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
        .local::<(String, bool)>("decision", &sink.thread.turn_id)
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
    assert_eq!(snapshot["items"].as_array().unwrap().len(), 1);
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
            "location":{"kind":"newWorktree","base":"HEAD"}
        }),
    );
    let id = start["threadId"].as_str().unwrap();
    let sink = {
        let db = app.lock().unwrap();
        Sink {
            app: app.clone(),
            thread: db.get("thread", id).unwrap(),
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
    let thread: Thread = db.get("thread", id).unwrap();
    assert!(thread.status == Status::Cancelled);
    assert_eq!(thread.base_commit.as_ref(), Some(&sha));
    let (root, _) = crate::projects::checkout::root(&db, &thread.project_id).unwrap();
    assert_eq!(
        crate::projects::checkout::current(&db, &thread, &root).unwrap(),
        folder
    );
}

#[test]
fn metadata_and_text_cannot_complete_each_others_key_fragments() {
    let key = "sample-only-key";
    for first in 1..key.len() {
        let (prefix, suffix) = key.split_at(first);
        let mut guard = MetadataGuard::default();
        assert!(!guard.allows(key, [prefix, suffix]));
        assert!(guard.allows(key, [prefix]));
        assert!(!guard.allows(key, [suffix]));
        for next in 0..suffix.len() {
            let mut guard = MetadataGuard::default();
            assert!(guard.allows(key, [prefix]));
            let (mut a, mut b) = (suffix[..next].to_owned(), suffix[next..].to_owned());
            guard.output(key, &mut a);
            guard.output(key, &mut b);
            assert_eq!(b, "[redacted]");
        }
        let mut guard = MetadataGuard::default();
        guard.output(key, &mut prefix.to_owned());
        assert!(!guard.allows(key, [suffix]));
    }
}

#[test]
fn redact_before_storage_across_every_chunk_boundary() {
    let key = r#"fixture-"key\part"#;
    let message = format!("🖥 {key} {key} tail fixt");
    for split in 0..=message.len() {
        if !message.is_char_boundary(split) {
            continue;
        }
        let mut f = Filter::default();
        let mut events = f.feed(key, false, &message[..split]);
        events.extend(f.feed(key, true, &message[split..]));
        events.extend(f.finish(key));
        let filtered: String = events
            .into_iter()
            .map(|event| match event {
                Event::Text(s) | Event::Tool(s) => s,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(filtered, "🖥 [redacted] [redacted] tail fixt");
    }
    assert!(contains_key(&json!({"contents":[{"value":key}]}), key));
    assert!(!contains_key(&json!({"safe":true}), key));
}
#[test]
fn preserve_tool_boundaries_while_redacting_across_roles() {
    let key = "local-key";
    type Parts<'a> = &'a [(bool, &'a str)];
    let cases: &[(Parts<'_>, Parts<'_>)] = &[
        (
            &[(true, "tool"), (false, "answer")],
            &[(true, "tool"), (false, "answer")],
        ),
        (
            &[(true, "tool"), (true, "other tool")],
            &[(true, "tool"), (true, "other tool")],
        ),
        (
            &[
                (true, "tool"),
                (true, "oc"),
                (false, "al-"),
                (true, "key done"),
            ],
            &[(true, "too[redacted]"), (true, " done")],
        ),
        (
            &[(false, "l"), (true, "oc"), (false, "al")],
            &[(false, "l"), (true, "oc"), (false, "al")],
        ),
    ];
    for (input, expected) in cases {
        let mut filter = Filter::default();
        let mut events = Vec::new();
        for &(tool, text) in *input {
            events.extend(filter.feed(key, tool, text));
        }
        events.extend(filter.finish(key));
        let actual: Vec<_> = events
            .iter()
            .map(|v| match v {
                Event::Tool(s) => (true, s.as_str()),
                Event::Text(s) => (false, s.as_str()),
                Event::Session(_) => unreachable!(),
            })
            .collect();
        assert_eq!(&actual, expected);
    }
}

#[test]
fn repeated_key_prefixes_match_whole_string_redaction() {
    for (key, text) in [
        ("aaab", "aaaaabaaabaaabaaaabaaa"),
        ("aba", "abababa [aba]aba ab"),
        ("x", "xxzzxx"),
    ] {
        for first in 0..=text.len() {
            for second in first..=text.len() {
                let mut f = Filter::default();
                let mut events = f.feed(key, true, &text[..first]);
                events.extend(f.feed(key, false, &text[first..second]));
                events.extend(f.feed(key, true, &text[second..]));
                events.extend(f.finish(key));
                let output: String = events
                    .into_iter()
                    .map(|e| match e {
                        Event::Text(text) | Event::Tool(text) => text,
                        Event::Session(_) => unreachable!(),
                    })
                    .collect();
                assert_eq!(output, text.replace(key, "[redacted]"), "{first} {second}");
            }
        }
    }
}

#[test]
fn saved_review_with_credential_in_path_or_text_is_unavailable() {
    let marker = "local-test-marker";
    for (path, body) in [(marker, "text"), ("file", marker)] {
        let mut patch = Patch {
            thread_id: uid(),
            turn_id: uid(),
            owner_id: uid(),
            available: true,
            omitted: false,
            preexisting: vec![path.into()],
            files: vec![FileChange {
                path: path.into(),
                status: "modified".into(),
                patch: body.into(),
                truncated: false,
            }],
        };
        protect_patch(&mut patch, marker);
        assert!(!patch.available);
        assert!(!serde_json::to_string(&patch).unwrap().contains(marker));
    }
}
