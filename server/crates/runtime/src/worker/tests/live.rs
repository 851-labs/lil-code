//! Exercise the same app, admission, subscription and finalization paths as
//! a provider, with control over the pieces and the instant the worker exits.

use super::{App, Outcome, Sink, json, offline, register};
use crate::{
    Update,
    api::owner_grant,
    uid,
    worker::{Review, Transcript, supervise},
};
use futures_util::StreamExt;
use miso_agents::{Event, Runtime};
use miso_store::kinds;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::time::{self, timeout};

fn start(app: &Arc<App>, project: &Value) -> Sink {
    let db = app.lock().unwrap();
    let tx = db.transaction().unwrap();
    let input = json!({"requestId":uid(),"agent":"fake","projectId":project,"prompt":"hello"});
    let turn = app
        .turns(&db, &owner_grant())
        .start_thread(serde_json::from_value(input).unwrap())
        .unwrap();
    tx.commit().unwrap();
    Sink::new(app.clone(), &turn.job)
}

fn reader(app: &Arc<App>, project: &Value) -> Value {
    app.execute(
        app.owner,
        "client.issue",
        json!({
            "requestId":uid(),"projectId":project,"scopes":["read"]
        }),
    )
    .unwrap()
}

fn read(sink: &Sink) -> Value {
    sink.app
        .execute(
            sink.app.owner,
            "thread.read",
            json!({
                "threadId":sink.thread.thread_id
            }),
        )
        .unwrap()
}

fn revision(app: &App) -> i64 {
    app.lock().unwrap().revision().unwrap()
}

#[tokio::test]
async fn deltas_join_to_the_saved_messages_on_utf8_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let (runtime, app, control) = offline(tmp.path()).await;
    let project = register(&app, tmp.path());
    let sink = start(&app, &project);
    let grant = reader(&app, &project);
    let token = grant["token"].as_str().unwrap();
    let mut changes = runtime.subscribe(token).await.unwrap();
    let mut hints = runtime.subscribe(token).await.unwrap();
    let mut output = Transcript::new(sink.clone());
    let text = format!(
        "{}{}{}",
        "a".repeat(2047),
        "😀界".repeat(5000),
        "\0".repeat(5000)
    );
    output.emit(Event::Text(text.clone())).unwrap();
    output.emit(Event::Text("!".into())).unwrap();
    assert_eq!(
        hints.recv().await.unwrap().project_id.as_deref(),
        project.as_str()
    );
    let partial = read(&sink);
    let older = app
        .execute(
            app.owner,
            "thread.read",
            json!({
                "threadId":sink.thread.thread_id,"before":1
            }),
        )
        .unwrap();
    assert_eq!(older["entries"], json!([]));
    sink.finish(Outcome::Completed, Review::unavailable(&sink.thread))
        .await;
    let done = read(&sink);
    assert_eq!(partial["entries"], done["entries"]);
    let items = &done["entries"].as_array().unwrap()[1..];
    assert_eq!(items.len(), 2);
    let mut joined = vec![String::new(); items.len()];
    loop {
        let event = timeout(Duration::from_secs(5), changes.next())
            .await
            .unwrap()
            .unwrap();
        let Update::Text(delta) = event else { break };
        let index = delta.position as usize - 2;
        assert_eq!(delta.thread_id, sink.thread.thread_id);
        assert_eq!(delta.turn_id, sink.thread.turn_id);
        assert_eq!(delta.entry_id, items[index]["entryId"]);
        assert_eq!(delta.position, items[index]["position"]);
        assert_eq!(delta.offset as usize, joined[index].len());
        assert!(!delta.text.is_empty());
        let frame = format!(
            "event: text\ndata: {}\n\n",
            serde_json::to_string(&delta).unwrap()
        );
        assert!(frame.len() < 16 * 1024);
        joined[index].push_str(&delta.text);
    }
    for (item, message) in items.iter().zip(&joined) {
        assert_eq!(item["text"], *message);
        assert!(message.len() <= 32 * 1024);
    }
    assert_eq!(joined.concat(), text + "!");
    control.shutdown().await;
}

#[tokio::test]
async fn many_pieces_share_one_save_and_reconnect_continues_from_the_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let (runtime, app, control) = offline(tmp.path()).await;
    let sink = start(&app, &Value::Null);
    let mut output = Transcript::new(sink.clone());
    let before = revision(&app);
    let piece = "x".repeat(60);
    for _ in 0..134 {
        output.emit(Event::Text(piece.clone())).unwrap();
    }
    assert_eq!(revision(&app), before);
    let grant = reader(&app, &Value::Null);
    let mut changes = runtime
        .subscribe(grant["token"].as_str().unwrap())
        .await
        .unwrap();
    let first = read(&sink);
    assert_eq!(first["entries"][1]["text"], piece.repeat(134));
    sink.checkpoint().unwrap();
    assert_eq!(revision(&app), before + 1);
    output.emit(Event::Text(" more".into())).unwrap();
    let Some(Update::Text(delta)) = changes.next().await else {
        panic!("checkpoint sent a hint or the next delta was lost");
    };
    assert_eq!(delta.entry_id, first["entries"][1]["entryId"]);
    assert_eq!(delta.offset, 134 * 60);
    let live = read(&sink);
    assert_eq!(live["entries"].as_array().unwrap().len(), 2);
    assert_eq!(live["entries"][1]["text"], piece.repeat(134) + &delta.text);
    let before_tool = revision(&app);
    output
        .emit(Event::Entry(
            crate::uid(),
            miso_protocol::EntryContent::Tool {
                call: miso_protocol::ToolCall::Other,
                state: miso_protocol::ToolState::Completed,
                output: Some("result".into()),
            },
        ))
        .unwrap();
    assert_eq!(revision(&app), before_tool + 2);
    let saved = app.lock().unwrap().page(&sink.thread, None, 1).unwrap();
    assert_eq!(
        saved.entries[1].message().unwrap().text,
        live["entries"][1]["text"]
    );
    assert!(matches!(
        saved.entries[2].kind,
        miso_protocol::EntryContent::Tool { .. }
    ));
    output.emit(Event::Text("after".into())).unwrap();
    sink.finish(Outcome::Completed, Review::unavailable(&sink.thread))
        .await;
    assert_eq!(read(&sink)["entries"][3]["position"], 4);
    assert!(output.emit(Event::Text("late".into())).is_err());
    control.shutdown().await;
}

#[tokio::test]
async fn accepted_steering_commits_the_previous_message_before_the_instruction() {
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(tmp.path()).await;
    let sink = start(&app, &Value::Null);
    let mut output = Transcript::new(sink.clone());
    output.emit(Event::Text("before".into())).unwrap();
    app.execute(
        app.owner,
        "turn.steer",
        json!({
            "requestId":uid(),"threadId":sink.thread.thread_id,
            "turnId":sink.thread.turn_id,"prompt":"redirect"
        }),
    )
    .unwrap();
    let delivery = output.steering().next().await.unwrap().unwrap();
    let before = revision(&app);
    output
        .emit(Event::Steered {
            id: delivery.id.clone(),
            prompt: Some(delivery.prompt),
        })
        .unwrap();
    assert_eq!(revision(&app), before + 2);
    let saved = app.lock().unwrap().page(&sink.thread, None, 1).unwrap();
    assert_eq!(saved.entries[1].message().unwrap().text, "before");
    assert_eq!(saved.entries[2].entry_id, delivery.id);
    assert!(saved.entries[2].message().unwrap().role == miso_protocol::Role::User);
    assert_eq!(saved.entries[2].message().unwrap().text, "redirect");
    output.emit(Event::Text("after".into())).unwrap();
    sink.finish(Outcome::Completed, Review::unavailable(&sink.thread))
        .await;
    let done = read(&sink);
    let items = done["entries"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[3]["text"], "after");
    for (index, item) in items.iter().enumerate() {
        assert_eq!(item["position"], index + 1);
    }
    control.shutdown().await;
}

#[tokio::test]
async fn stopping_rejects_late_output_and_completion_saves_the_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(tmp.path()).await;
    let sink = start(&app, &Value::Null);
    let mut output = Transcript::new(sink.clone());
    output.emit(Event::Text("prefix".into())).unwrap();
    app.execute(
        app.owner,
        "turn.cancel",
        json!({
            "requestId":uid(),"threadId":sink.thread.thread_id,"turnId":sink.thread.turn_id
        }),
    )
    .unwrap();
    let stopped = revision(&app);
    assert!(output.emit(Event::Text("late".into())).is_err());
    assert!(
        output
            .emit(Event::Entry(
                crate::uid(),
                miso_protocol::EntryContent::Tool {
                    call: miso_protocol::ToolCall::Other,
                    state: miso_protocol::ToolState::Completed,
                    output: Some("late".into())
                }
            ))
            .is_err()
    );
    assert!(sink.checkpoint().is_err());
    assert_eq!(revision(&app), stopped);
    drop(output);
    sink.finish(Outcome::Interrupted, Review::unavailable(&sink.thread))
        .await;
    let done = read(&sink);
    assert_eq!(done["thread"]["status"], "cancelled");
    assert_eq!(done["entries"][1]["text"], "prefix");
    assert!(app.live.current(&sink.thread).is_none());
    control.shutdown().await;
}

#[tokio::test]
async fn supervisor_keeps_text_when_the_worker_panics() {
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(tmp.path()).await;
    let sink = start(&app, &Value::Null);
    let mut output = Transcript::new(sink.clone());
    let worker = tokio::spawn(async move {
        output.emit(Event::Text("partial".into())).unwrap();
        panic!("simulated provider panic");
    });
    supervise(&sink, worker).await;
    let done = read(&sink);
    assert_eq!(done["thread"]["status"], "interrupted");
    assert_eq!(done["entries"][1]["text"], "partial");
    control.shutdown().await;
}

#[tokio::test]
async fn stalled_provider_saves_once_without_another_event() {
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(tmp.path()).await;
    let mut changes = app.bus.subscribe();
    let start = app
        .execute(
            app.owner,
            "thread.start",
            json!({
                "requestId":uid(),"agent":"fake","prompt":"wait"
            }),
        )
        .unwrap();
    let id = start["threadId"].as_str().unwrap();
    let thread = app.lock().unwrap().get(kinds::THREAD, id).unwrap();
    time::pause();
    while app.live.current(&thread).is_none() {
        changes.recv().await.unwrap();
    }
    let saved = || app.lock().unwrap().page(&thread, None, 1).unwrap().entries;
    assert_eq!(saved().len(), 1);
    let before = revision(&app);
    time::sleep(Duration::from_millis(1050)).await;
    assert_eq!(saved()[1].message().unwrap().text, "waiting");
    assert_eq!(revision(&app), before + 1);
    time::sleep(Duration::from_secs(2)).await;
    assert_eq!(revision(&app), before + 1);
    app.execute(
        app.owner,
        "turn.cancel",
        json!({
            "requestId":uid(),"threadId":id,"turnId":start["turnId"]
        }),
    )
    .unwrap();
    control.shutdown().await;
}

#[tokio::test]
async fn lagged_revoked_and_unrelated_readers_cannot_receive_unchecked_text() {
    let tmp = tempfile::tempdir().unwrap();
    let (runtime, app, control) = offline(tmp.path()).await;
    let project = register(&app, tmp.path());
    let sink = start(&app, &Value::Null);
    let mut output = Transcript::new(sink.clone());
    let unrelated = reader(&app, &project);
    let revoked = reader(&app, &Value::Null);
    let slow = reader(&app, &Value::Null);
    let mut other = runtime
        .subscribe(unrelated["token"].as_str().unwrap())
        .await
        .unwrap();
    let mut idle = runtime
        .subscribe(revoked["token"].as_str().unwrap())
        .await
        .unwrap();
    let mut behind = runtime
        .subscribe(slow["token"].as_str().unwrap())
        .await
        .unwrap();
    output.emit(Event::Text("queued".into())).unwrap();
    app.execute(
        app.owner,
        "client.revoke",
        json!({
            "requestId":uid(),"clientId":revoked["clientId"]
        }),
    )
    .unwrap();
    output.emit(Event::Text("new".into())).unwrap();
    assert!(idle.next().await.is_none());
    app.notify(crate::Change::Refresh);
    assert!(matches!(other.next().await, Some(Update::Changed(_))));
    for _ in 0..4096 {
        output.emit(Event::Text("x".into())).unwrap();
    }
    let Some(Update::Changed(refresh)) = behind.next().await else {
        panic!("lagged reader did not get a refresh");
    };
    assert!(refresh.project_id.is_none());
    sink.finish(Outcome::Completed, Review::unavailable(&sink.thread))
        .await;
    control.shutdown().await;
}

#[tokio::test]
async fn all_terminal_states_close_work_and_preserve_positions_and_start_time() {
    use miso_protocol::{CompactionState, EntryContent, ToolCall, ToolState};
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(tmp.path()).await;
    for (status, outcome) in [
        ("completed", Outcome::Completed),
        ("interrupted", Outcome::Interrupted),
        ("failed", Outcome::Failed("timeout")),
        ("cancelled", Outcome::Interrupted),
    ] {
        let sink = start(&app, &Value::Null);
        let thread = &sink.thread;
        let mut output = Transcript::new(sink.clone());
        output.emit(Event::Text("note".into())).unwrap();
        output
            .emit(Event::Entry(
                uid(),
                EntryContent::Tool {
                    state: ToolState::Running,
                    call: ToolCall::Other,
                    output: None,
                },
            ))
            .unwrap();
        output
            .emit(Event::Entry(
                uid(),
                EntryContent::Compaction {
                    state: CompactionState::Running,
                },
            ))
            .unwrap();
        output.emit(Event::Text("tail".into())).unwrap();
        let before = read(&sink);
        let start = &before["turns"][0]["startedAt"];
        assert!(start.is_number() && before["turns"][0]["finishedAt"].is_null());
        if status == "cancelled" {
            app.execute(
                app.owner,
                "turn.cancel",
                json!({"requestId":uid(),"threadId":thread.thread_id,"turnId":thread.turn_id}),
            )
            .unwrap();
        }
        sink.finish(outcome, Review::unavailable(thread)).await;
        let after = read(&sink);
        let turn = &after["turns"][0];
        assert_eq!(turn["status"], status);
        assert_eq!(turn["startedAt"], *start);
        assert!(turn["finishedAt"].as_u64().unwrap() >= start.as_u64().unwrap());
        let db = app.lock().unwrap();
        for (i, entry) in before["entries"].as_array().unwrap().iter().enumerate() {
            let stored = db
                .get(kinds::ENTRY, entry["entryId"].as_str().unwrap())
                .unwrap();
            assert_eq!(stored.position as usize, i + 1);
            assert_eq!(json!(stored), after["entries"][i]);
        }
        assert_eq!(after["entries"][2]["state"], "interrupted");
        assert_eq!(after["entries"][3]["state"], "completed");
        assert_eq!(after["entries"][4]["text"], "tail");
    }
    control.shutdown().await;
}

#[tokio::test]
async fn late_phase_updates_all_pieces_of_one_message_only() {
    use miso_protocol::MessagePhase;
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(tmp.path()).await;
    let sink = start(&app, &Value::Null);
    let mut output = Transcript::new(sink.clone());
    output
        .emit(Event::Codex(1, None, "x".repeat(40000)))
        .unwrap();
    let before = read(&sink);
    output
        .emit(Event::Codex(1, Some(MessagePhase::Progress), String::new()))
        .unwrap();
    output
        .emit(Event::Codex(2, Some(MessagePhase::Answer), "done".into()))
        .unwrap();
    sink.finish(Outcome::Completed, Review::unavailable(&sink.thread))
        .await;
    let done = read(&sink);
    for i in [1, 2] {
        assert_eq!(
            done["entries"][i]["entryId"],
            before["entries"][i]["entryId"]
        );
        assert_eq!(done["entries"][i]["phase"], "progress");
    }
    assert_eq!(done["entries"][3]["phase"], "answer");
    control.shutdown().await;
}
