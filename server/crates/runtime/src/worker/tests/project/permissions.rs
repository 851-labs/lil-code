//! Invoke the host callbacks directly so a faulty adapter cannot bypass policy.
use super::{Fixture, TEST_KEY};
use crate::{
    api::owner_grant,
    threads::pending,
    uid,
    worker::{Review, Sink, Transcript, provider_task},
};
use miso_agents::{Event, Interrupted, Outcome, ProjectTool, Runtime};
use miso_protocol::{Access, AccountAuth, ToolState};
use serde_json::{Value, json};
use std::{fs, time::Duration};
use tokio::time::timeout;

const PROVIDERS: [(&str, AccountAuth); 3] = [
    ("codex", AccountAuth::Subscription),
    ("claude", AccountAuth::Subscription),
    ("codex", AccountAuth::ApiKey),
];

fn read() -> ProjectTool {
    ProjectTool::ReadFile {
        path: "demo.txt".into(),
    }
}

fn create() -> ProjectTool {
    ProjectTool::CreateFile {
        path: "new.txt".into(),
        text: "new".into(),
    }
}

fn write(version: &str) -> ProjectTool {
    ProjectTool::WriteFile {
        path: "demo.txt".into(),
        version: version.into(),
        text: "updated".into(),
    }
}

impl Fixture {
    async fn blocked(&self, tool: ProjectTool) {
        let result = timeout(Duration::from_secs(2), self.tool(tool))
            .await
            .expect("forbidden operation waited for approval")
            .unwrap();
        assert!(result.is_err_and(|e| e.is::<Interrupted>()));
        let db = self.app().lock().unwrap();
        let (thread, _) = self.sink.current(&db).unwrap();
        assert!(pending(&db, &thread).unwrap().is_none());
    }

    async fn successful(&self, tool: ProjectTool) -> Value {
        let reply = self.tool(tool).await.unwrap().unwrap();
        assert!(reply.outcome == ToolState::Completed);
        serde_json::from_str(&reply.text).unwrap()
    }

    fn issue(&self, scopes: &[&str]) -> String {
        let grant = self
            .app()
            .execute(
                self.app().owner,
                "client.issue",
                json!({
                    "requestId":uid(), "projectId":self.sink.thread.project_id,
                    "accountId":self.sink.thread.account_id, "scopes":scopes
                }),
            )
            .unwrap();
        grant["clientId"].as_str().unwrap().into()
    }
}

#[tokio::test]
async fn no_access_keeps_the_project_assignment_but_never_the_folder() {
    for (agent, auth) in PROVIDERS {
        let tmp = tempfile::tempdir().unwrap();
        let test = Fixture::with_policy(tmp.path(), agent, auth, Access::None).await;
        assert!(test.sink.thread.project_id.is_some());
        assert!(test.sink.folder.as_os_str().is_empty());
        test.blocked(read()).await;
        test.blocked(create()).await;
    }
}

#[tokio::test]
async fn lowering_access_replays_messages_without_the_previous_session_or_tools() {
    for (agent, auth) in PROVIDERS {
        let tmp = tempfile::tempdir().unwrap();
        let test = Fixture::with_policy(tmp.path(), agent, auth, Access::Edit).await;
        let mut previous = Transcript::new(test.sink.clone());
        previous
            .emit(Event::Session("old-tool-session".into()))
            .unwrap();
        previous
            .emit(Event::Entry(
                crate::uid(),
                miso_protocol::EntryContent::Tool {
                    call: miso_protocol::ToolCall::Other,
                    state: miso_protocol::ToolState::Completed,
                    output: Some("private-tool-result".into()),
                },
            ))
            .unwrap();
        previous
            .emit(Event::Text("previous answer".into()))
            .unwrap();
        let thread = &test.sink.thread;
        test.sink
            .finish(Outcome::Completed, Review::unavailable(thread))
            .await;

        // Access off must work even when the old project is unavailable.
        fs::remove_dir(&test.sink.folder).unwrap();
        let job = {
            let db = test.app().lock().unwrap();
            let tx = db.transaction().unwrap();
            let input = json!({
                "threadId":thread.thread_id, "expectedHeadTurnId":thread.turn_id,
                "requestId":uid(), "access":"none", "prompt":"next request"
            });
            let turn = test
                .app()
                .turns(&db, &owner_grant())
                .start_turn(serde_json::from_value(input).unwrap())
                .unwrap();
            tx.commit().unwrap();
            turn.job
        };
        let sink = Sink::new(test.app().clone(), &job);
        assert!(sink.folder.as_os_str().is_empty());
        let Ok(task) = provider_task(*job, &sink, false) else {
            panic!("unable to replay history")
        };
        assert_eq!(task.access, Access::None);
        assert!(task.session.is_none());
        assert!(task.cwd.as_os_str().is_empty());
        assert!(task.prompt.contains("Test"));
        assert!(task.prompt.contains("previous answer"));
        assert!(task.prompt.ends_with("next request"));
        assert!(!task.prompt.contains("old-tool-session"));
        assert!(!task.prompt.contains("private-tool-result"));
        assert!(previous.project(read()).await.is_err());
    }
}

#[tokio::test]
async fn read_only_inspection_never_offers_to_run_a_command_or_save_a_file() {
    for (agent, auth) in PROVIDERS {
        let tmp = tempfile::tempdir().unwrap();
        let test = Fixture::with_policy(tmp.path(), agent, auth, Access::Read).await;
        let file = test.sink.folder.join("demo.txt");
        fs::write(&file, "initial").unwrap();
        test.successful(ProjectTool::ListFiles {
            path: String::new(),
        })
        .await;
        test.successful(ProjectTool::SearchFiles {
            query: "initial".into(),
        })
        .await;
        let original = test.successful(read()).await;
        assert_eq!(original["text"], "initial");
        test.blocked(write(original["version"].as_str().unwrap()))
            .await;
        test.blocked(create()).await;
        test.blocked(ProjectTool::RunCommand {
            command: "pwd".into(),
        })
        .await;
        assert!(
            !Transcript::new(test.sink.clone())
                .approve(json!({"kind":"command","command":"pwd"}))
                .await
                .unwrap()
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "initial");
        assert!(!test.sink.folder.join("new.txt").exists());
    }
}

#[tokio::test]
async fn scoped_client_needs_a_live_matching_file_grant_and_cannot_use_a_subscription() {
    for auth in [AccountAuth::Subscription, AccountAuth::ApiKey] {
        let tmp = tempfile::tempdir().unwrap();
        let mut test = Fixture::with_policy(tmp.path(), "codex", auth, Access::Edit).await;
        fs::write(test.sink.folder.join("demo.txt"), "initial").unwrap();
        test.sink.client_id = test.issue(&["run", "fileRead"]);
        test.blocked(read()).await;
        test.sink.client_id = test.issue(&["run", "fileRead", "fileWrite"]);
        if auth == AccountAuth::Subscription {
            test.blocked(read()).await;
            continue;
        }
        assert_eq!(test.successful(read()).await["text"], "initial");
        let task = test.tool(create());
        let preview = test.preview().await;
        test.app()
            .execute(
                test.app().owner,
                "client.revoke",
                json!({
                    "requestId":uid(), "clientId":test.sink.client_id
                }),
            )
            .unwrap();
        test.answer(&preview, "allowOnce");
        assert!(task.await.unwrap().is_err_and(|e| e.is::<Interrupted>()));
        assert!(!test.sink.folder.join("new.txt").exists());
    }
}

#[tokio::test]
async fn key_rotation_and_key_bearing_previews_cannot_authorize_a_save() {
    let tmp = tempfile::tempdir().unwrap();
    let test = Fixture::with_policy(tmp.path(), "codex", AccountAuth::ApiKey, Access::Edit).await;
    let file = test.sink.folder.join("demo.txt");
    fs::write(&file, TEST_KEY).unwrap();
    let folder = &test.sink.folder;
    let identity = miso_projects::identity(folder).unwrap();
    let version = miso_projects::Checkout::open(folder.clone(), identity)
        .unwrap()
        .read_file("demo.txt")
        .unwrap()
        .version;
    test.blocked(read()).await;
    test.blocked(write(&version)).await;
    test.blocked(ProjectTool::CreateFile {
        path: "new.txt".into(),
        text: TEST_KEY.into(),
    })
    .await;
    let task = test.tool(create());
    let preview = test.preview().await;
    test.app().execute(test.app().owner, "account.save", json!({
        "requestId":uid(),"agent":"codex","name":"Test","accountId":test.sink.thread.account_id,
        "credential":"replacement-fixture-credential"
    })).unwrap();
    test.answer(&preview, "allowOnce");
    assert!(task.await.unwrap().is_err_and(|e| e.is::<Interrupted>()));
    assert!(!test.sink.folder.join("new.txt").exists());
}

#[tokio::test]
async fn revocation_fences_text_before_the_worker_polls_access_lost() {
    let tmp = tempfile::tempdir().unwrap();
    let mut test =
        Fixture::with_policy(tmp.path(), "codex", AccountAuth::ApiKey, Access::Edit).await;
    test.sink.client_id = test.issue(&["run", "fileRead", "fileWrite"]);
    let sink = &test.sink;
    let mut output = Transcript::new(sink.clone());
    output.emit(Event::Text("allowed".into())).unwrap();
    test.app()
        .execute(
            test.app().owner,
            "client.revoke",
            json!({"requestId":uid(),"clientId":sink.client_id}),
        )
        .unwrap();

    // A synchronous callback can run before the supervisor gets another poll.
    let cursor = test.app().journal.cursor();
    let events = test.app().bus.subscribe();
    assert!(
        output
            .emit(Event::Text("late".into()))
            .is_err_and(|e| e.is::<Interrupted>())
    );
    assert!(sink.checkpoint().is_err());
    assert!(events.is_empty());
    assert_eq!(test.app().journal.cursor(), cursor);
    sink.finish(Outcome::Interrupted, Review::unavailable(&sink.thread))
        .await;
    let saved = test
        .app()
        .lock()
        .unwrap()
        .page(&sink.thread, None, 1)
        .unwrap();
    assert_eq!(saved.entries.len(), 2);
    assert_eq!(saved.entries[1].message().unwrap().text, "allowed");
}

#[tokio::test]
async fn tool_fields_cannot_publish_the_turn_credential() {
    use miso_protocol::{EntryContent, SearchScope, ToolCall};
    let tmp = tempfile::tempdir().unwrap();
    let test = Fixture::with_policy(tmp.path(), "codex", AccountAuth::ApiKey, Access::Edit).await;
    let mut transcript = Transcript::new(test.sink.clone());
    let secret = || Some(TEST_KEY.to_owned());
    for (call, output) in [
        (
            ToolCall::Command {
                command: secret(),
                exit_code: None,
            },
            None,
        ),
        (ToolCall::List { path: secret() }, None),
        (ToolCall::Read { path: secret() }, None),
        (
            ToolCall::Edit {
                path: secret(),
                created: Some(false),
                added: None,
                removed: None,
            },
            None,
        ),
        (
            ToolCall::Search {
                query: secret(),
                scope: Some(SearchScope::Files),
            },
            None,
        ),
        (
            ToolCall::Command {
                command: Some("echo".into()),
                exit_code: Some(0),
            },
            secret(),
        ),
    ] {
        let id = uid();
        let state = if output.is_some() {
            ToolState::Completed
        } else {
            ToolState::Running
        };
        assert!(
            transcript
                .emit(Event::Entry(
                    id.clone(),
                    EntryContent::Tool {
                        call,
                        state,
                        output
                    }
                ))
                .is_err()
        );
        assert!(
            test.app()
                .lock()
                .unwrap()
                .find(miso_store::kinds::ENTRY, &id)
                .unwrap()
                .is_none()
        );
    }
}
