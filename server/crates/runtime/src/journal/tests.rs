use super::*;
use crate::{api::owner_grant, open};
use futures_util::FutureExt;
use miso_protocol::RemovedKind;
use miso_store::testing::Faults;
use serde_json::json;

fn remove(batch: &mut Batch, id: &str) -> Result<()> {
    batch.push(
        Audience::Shared,
        Change::Removed {
            kind: RemovedKind::Account,
            id: id.into(),
        },
    )
}

#[test]
fn eviction_never_leaves_a_partial_commit() {
    let log = Journal::default();
    let grant = owner_grant();
    let mut slow = log.position(&log.cursor());
    log.publish(|batch| {
        remove(batch, "one")?;
        remove(batch, "two")
    });
    assert!(matches!(
        log.next(&mut slow, &grant),
        Next::Event(Frame { id: None, .. })
    ));
    let mut boundary = log.position(&log.cursor());
    for _ in 0..MAX_EVENTS - 1 {
        log.publish(|batch| remove(batch, "next"));
    }
    assert!(matches!(log.next(&mut slow, &grant), Next::Reset));
    assert!(matches!(log.next(&mut boundary, &grant), Next::Event(_)));
    assert_eq!(log.lock().count, MAX_EVENTS - 1);

    let mut recent = log.position(&log.cursor());
    let payload = "x".repeat(256 * 1024);
    for _ in 0..64 {
        log.publish(|batch| remove(batch, &payload));
    }
    assert!(log.lock().bytes <= MAX_BYTES);
    assert!(matches!(log.next(&mut recent, &grant), Next::Reset));
    let mut before = log.position(&log.cursor());
    log.publish(|batch| {
        for _ in 0..64 {
            remove(batch, &payload)?;
        }
        Ok(())
    });
    assert!(matches!(log.next(&mut before, &grant), Next::Reset));
    assert!(matches!(
        log.next(&mut log.position(&log.cursor()), &grant),
        Next::Wait
    ));
}

#[tokio::test]
async fn queued_events_do_not_need_the_database_and_slow_subscribers_reset() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = open(
        &root.path().join("profile"),
        "isolated replay test",
        Default::default(),
        Some(([127, 0, 0, 1], 8765).into()),
        true,
    )
    .await
    .unwrap();
    let app = control.app();
    let grant = runtime
        .call(
            &owner,
            "client.issue",
            json!({"requestId":"issue","scopes":["read"]}),
        )
        .await
        .unwrap();
    let token = grant["token"].as_str().unwrap();
    let cursor = app.journal.cursor();
    let mut reader = runtime.changes(token, &cursor).await.unwrap();
    let slow = runtime.changes(token, &cursor).await.unwrap();
    let input = json!({"requestId":"section","name":"First"});
    app.lock().unwrap().fail_receipt_writes(true).unwrap();
    assert!(
        runtime
            .call(&owner, "section.create", input.clone())
            .await
            .is_err()
    );
    assert_eq!(app.journal.cursor(), cursor);
    app.lock().unwrap().fail_receipt_writes(false).unwrap();
    runtime.call(&owner, "section.create", input).await.unwrap();
    for i in 0..4 {
        runtime
            .call(
                &owner,
                "account.save",
                json!({"requestId":format!("a{i}"),"name":format!("Account {i}"),"agent":"fake"}),
            )
            .await
            .unwrap();
    }
    {
        let _guard = app.lock().unwrap();
        for name in ["sidebar", "account", "account", "account", "account"] {
            assert_eq!(reader.next().now_or_never().unwrap().unwrap().name, name);
        }
        assert!(reader.next().now_or_never().is_none());
        for _ in 0..MAX_EVENTS {
            app.journal.publish(|batch| remove(batch, "synthetic"));
        }
    }
    for mut stream in [slow, runtime.changes(token, &cursor).await.unwrap()] {
        assert_eq!(stream.next().await.unwrap().name, "reset");
        assert!(stream.next().await.is_none());
    }
    control.shutdown().await;
}
