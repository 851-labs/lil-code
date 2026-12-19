//! Exercise real admission, the host tool boundary and decisions with no CLI
//! installed or started. The test acts as the already isolated provider.
use super::{App, Providers, Sink, register};
use crate::{api::owner_grant, threads::pending, uid, worker::Transcript};
use lil_code_agents::{Interrupted, ProjectResult, ProjectTool, Provider, Runtime};
use lil_code_protocol::{Approval, ToolOutcome};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::symlink, path::Path, sync::Arc, time::Duration};
use tokio::{task::JoinHandle, time::timeout};

struct Fixture {
    sink: Sink,
    _runtime: crate::Runtime,
}

impl Fixture {
    async fn new(parent: &Path) -> Self {
        let providers = Providers {
            codex: Some(parent.join("never-launched")),
            network: true,
            ..Default::default()
        };
        let (runtime, _, control) = crate::open(
            &parent.join("profile"),
            "isolated project tests",
            providers,
            Some(([127, 0, 0, 1], 8765).into()),
            true,
        )
        .await
        .unwrap();
        let app = control.app();
        let project = register(&app, parent);
        let call = |name, input| app.execute(app.owner, name, input).unwrap();
        let account = call(
            "account.save",
            json!({"requestId":"save","agent":"codex","name":"Test"}),
        );
        call(
            "account.bind",
            json!({"requestId":"bind","accountId":account["accountId"],"connected":true}),
        );
        let input = json!({
            "requestId":"start","agent":"codex","accountId":account["accountId"],"projectId":project,
            "access":"edit","subscriptionMode":"project","prompt":"Test"
        });
        let job = {
            let db = app.lock().unwrap();
            let tx = db.transaction().unwrap();
            let turn = app
                .turns(&db, &owner_grant())
                .start_thread(serde_json::from_value(input).unwrap())
                .unwrap();
            tx.commit().unwrap();
            turn.job
        };
        assert!(matches!(job.provider, Provider::CodexProject));
        Self {
            sink: Sink::new(app, &job),
            _runtime: runtime,
        }
    }

    fn app(&self) -> &Arc<App> {
        &self.sink.app
    }

    fn tool(&self, tool: ProjectTool) -> JoinHandle<anyhow::Result<ProjectResult>> {
        let transcript = Transcript::new(self.sink.clone(), Provider::CodexProject);
        tokio::spawn(transcript.project(tool))
    }

    async fn preview(&self) -> Approval {
        let mut changes = self.app().bus.subscribe();
        timeout(Duration::from_secs(5), async {
            loop {
                {
                    let db = self.app().lock().unwrap();
                    let (live, _) = self.sink.current(&db).unwrap();
                    if let Some(action) = pending(&db, &live).unwrap() {
                        return action;
                    }
                }
                changes.recv().await.unwrap();
            }
        })
        .await
        .expect("No approval appeared")
    }

    fn response(&self, preview: &Approval, decision: &str) -> Value {
        json!({"requestId":uid(),"threadId":preview.thread_id,"turnId":preview.turn_id,
               "approvalId":preview.approval_id,"decision":decision})
    }

    fn answer(&self, preview: &Approval, decision: &str) {
        self.app()
            .execute(
                self.app().owner,
                "approval.respond",
                self.response(preview, decision),
            )
            .unwrap();
    }
}

#[tokio::test]
async fn stale_file_and_client_grants_cannot_change_approved_data() {
    let tmp = tempfile::tempdir().unwrap();
    let test = Fixture::new(tmp.path()).await;
    let path = test.sink.folder.join("demo.txt");
    fs::write(&path, "initial").unwrap();
    let read = || ProjectTool::ReadFile {
        path: "demo.txt".into(),
    };
    let chat = Transcript::new(test.sink.clone(), Provider::CodexLogin);
    assert!(chat.project(read()).await.is_err());
    let value = test.tool(read()).await.unwrap().unwrap();
    assert!(value.outcome == ToolOutcome::Completed);
    let file: Value = serde_json::from_str(&value.text).unwrap();
    assert_eq!(file["text"], "initial");
    let write = || ProjectTool::WriteFile {
        path: "demo.txt".into(),
        text: "after".into(),
        version: file["version"].as_str().unwrap().into(),
    };
    let change = test.tool(write());
    let first = test.preview().await;
    assert_eq!(
        first.action["changes"][0],
        json!({"type":"diff","path":"demo.txt","oldText":"initial","newText":"after"})
    );
    let grant = test
        .app()
        .execute(
            test.app().owner,
            "client.issue",
            json!({
                "requestId":"issue","projectId":test.sink.thread.project_id,"scopes":["approve"]
            }),
        )
        .unwrap();
    let token = blake3::hash(grant["token"].as_str().unwrap().as_bytes());
    let error = test
        .app()
        .execute(
            *token.as_bytes(),
            "approval.respond",
            test.response(&first, "allowOnce"),
        )
        .unwrap_err();
    assert_eq!(error.code, "forbidden");
    test.answer(&first, "deny");
    assert!(change.await.unwrap().unwrap().outcome == ToolOutcome::Declined);
    assert_eq!(fs::read_to_string(&path).unwrap(), "initial");

    let change = test.tool(write());
    let second = test.preview().await;
    assert_ne!(first.approval_id, second.approval_id);
    assert_eq!(
        test.app()
            .execute(
                test.app().owner,
                "approval.respond",
                test.response(&first, "allowOnce")
            )
            .unwrap_err()
            .code,
        "stale_approval"
    );
    fs::write(&path, "editor").unwrap();
    test.answer(&second, "allowOnce");
    assert!(change.await.unwrap().unwrap().outcome == ToolOutcome::Failed);
    assert_eq!(fs::read_to_string(path).unwrap(), "editor");
}

#[tokio::test]
async fn revoked_login_and_replaced_directory_block_an_already_requested_save() {
    for replace in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let test = Fixture::new(tmp.path()).await;
        let task = test.tool(ProjectTool::CreateFile {
            path: "new.txt".into(),
            text: "hello".into(),
        });
        let preview = test.preview().await;
        if replace {
            fs::rename(&test.sink.folder, tmp.path().join("old")).unwrap();
            fs::create_dir(&test.sink.folder).unwrap();
        } else {
            test.app().execute(test.app().owner,"account.bind",json!({
                "requestId":"disconnect","accountId":test.sink.thread.account_id,"connected":false
            })).unwrap();
        }
        test.answer(&preview, "allowOnce");
        assert!(
            task.await
                .unwrap()
                .is_err_and(|err| err.is::<Interrupted>())
        );
        assert!(!test.sink.folder.join("new.txt").exists());
        assert!(!tmp.path().join("old/new.txt").exists());
    }
}

#[tokio::test]
async fn commands_need_approval_and_only_see_a_private_source_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let test = Fixture::new(tmp.path()).await;
    let root = &test.sink.folder;
    fs::write(root.join("demo.txt"), "original").unwrap();
    fs::write(root.join(".env"), "private input").unwrap();
    let outside = tmp.path().join("login");
    fs::write(&outside, "private input").unwrap();
    fs::hard_link(&outside, root.join("hard")).unwrap();
    symlink(&outside, root.join("alias")).unwrap();
    for path in ["alias", "hard", ".env", "../login", "/etc/passwd"] {
        let reply = test
            .tool(ProjectTool::ReadFile { path: path.into() })
            .await
            .unwrap()
            .unwrap();
        assert!(reply.outcome == ToolOutcome::Failed);
        assert!(!reply.text.contains("private input"));
    }
    let script = format!(
        r#"test "$(cat demo.txt)" = original && test ! -e alias && test ! -e hard && test ! -e .env && test -z "$OPENAI_API_KEY$ANTHROPIC_API_KEY$LIL_CODE_TOKEN$SSH_AUTH_SOCK" && ! cat '{}' && ! cat "$HOME/.codex/auth.json" && echo temporary > demo.txt && echo TEST_OK"#,
        outside.display()
    );
    let run = || ProjectTool::RunCommand {
        command: script.clone(),
    };
    let denied = test.tool(run());
    let first = test.preview().await;
    assert_eq!(first.action["kind"], "command");
    assert_eq!(first.action["command"], script);
    test.answer(&first, "deny");
    assert!(denied.await.unwrap().unwrap().outcome == ToolOutcome::Declined);
    let allowed = test.tool(run());
    test.answer(&test.preview().await, "allowOnce");
    let reply = allowed.await.unwrap().unwrap();
    assert!(reply.outcome == ToolOutcome::Completed, "{}", reply.text);
    assert!(!reply.text.contains("private input"));
    let result: Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(result["stdout"], "TEST_OK\n");
    assert_eq!(result["exitCode"], 0);
    assert_eq!(
        fs::read_to_string(root.join("demo.txt")).unwrap(),
        "original"
    );
}
