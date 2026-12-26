//! Exercise real admission, the host tool boundary and decisions. Only the
//! compiled offline fixture ever runs. It cannot access a native login.
mod permissions;

use super::{App, Providers, Sink, register};
use crate::{api::owner_grant, threads::pending, uid, worker::Transcript};
use miso_agents::{Interrupted, ProjectResult, ProjectTool, Provider, Runtime};
use miso_protocol::{Access, AccountAuth, Approval, ToolState};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::symlink, path::Path, sync::Arc, time::Duration};
use tokio::{task::JoinHandle, time::timeout};

// Include a JSON escape so the checks also exercise decoded file contents.
const TEST_KEY: &str = "isolated-fixture-\"credential";

struct Fixture {
    sink: Sink,
    _runtime: crate::Runtime,
}

impl Fixture {
    async fn new(parent: &Path) -> Self {
        Self::with_agent(parent, "codex").await
    }

    async fn with_agent(parent: &Path, agent: &str) -> Self {
        Self::with_policy(parent, agent, AccountAuth::Subscription, Access::Edit).await
    }

    async fn with_policy(parent: &Path, agent: &str, auth: AccountAuth, access: Access) -> Self {
        let providers = Providers {
            codex: Some(parent.join("never-launched")),
            claude: Some(parent.join("never-launched")),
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
        let mut save = json!({"requestId":"save","agent":agent,"auth":auth,"name":"Test"});
        if auth == AccountAuth::ApiKey {
            save["credential"] = json!(TEST_KEY);
        }
        let account = call("account.save", save);
        if auth == AccountAuth::Subscription {
            call(
                "account.bind",
                json!({"requestId":"bind","accountId":account["accountId"],"connected":true}),
            );
        }
        let input = json!({
            "requestId":"start","agent":agent,"accountId":account["accountId"],"projectId":project,
            "access":access,"prompt":"Test"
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
        assert_eq!(job.provider.native(), auth == AccountAuth::Subscription);
        assert_eq!(job.provider.project(access), access != Access::None);
        Self {
            sink: Sink::new(app, &job),
            _runtime: runtime,
        }
    }

    fn app(&self) -> &Arc<App> {
        &self.sink.app
    }

    fn tool(&self, tool: ProjectTool) -> JoinHandle<anyhow::Result<ProjectResult>> {
        let transcript = Transcript::new(self.sink.clone());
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
async fn claude_project_runs_node_tests_without_a_network_or_login_grant() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let test = Fixture::with_agent(&root, "claude").await;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cli/tests/fixtures");
    let binary = root.join("offline");
    assert!(
        std::process::Command::new("rustc")
            .arg("--edition=2024")
            .arg(fixtures.join("subscription.rs"))
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let folder = &test.sink.folder;
    fs::write(folder.join("demo.txt"), "initial\n").unwrap();
    fs::copy(fixtures.join("demo.test.mjs"), folder.join("demo.test.mjs")).unwrap();
    let task = miso_agents::Task {
        provider: Provider::ClaudeProject,
        prompt: "make change".into(),
        image_urls: vec![],
        cwd: Default::default(),
        access: Access::Edit,
        model: None,
        effort: None,
        session: None,
    };
    let providers = Providers {
        claude: Some(binary),
        network: false,
        ..Default::default()
    };
    let transcript = Transcript::new(test.sink.clone());
    let profile = root.join("profile");
    let id = &test.sink.thread.thread_id;
    let worker = miso_agents::run(&providers, &profile, id, task, transcript);
    tokio::pin!(worker);
    // An early fixture exit must report the adapter outcome immediately,
    // instead of waiting for an approval that can no longer arrive.
    for (kind, decision) in [
        ("fileChange", "deny"),
        ("fileChange", "allowOnce"),
        ("command", "allowOnce"),
    ] {
        let proposal = tokio::select! {
            outcome = &mut worker => panic!("Claude exited before {kind} {decision}: {outcome:?}"),
            preview = test.preview() => preview,
        };
        assert_eq!(proposal.action["kind"], kind);
        test.answer(&proposal, decision);
    }
    let outcome = timeout(Duration::from_secs(18), worker).await.unwrap();
    assert_eq!(outcome, miso_agents::Outcome::Completed);
    assert_eq!(
        fs::read_to_string(folder.join("demo.txt")).unwrap(),
        "fixed\n"
    );
    assert!(!folder.join("denied.txt").exists());
    let view = test
        .app()
        .execute(test.app().owner, "thread.read", json!({"threadId":id}))
        .unwrap();
    let items = view["entries"].to_string();
    assert!(items.contains("the approved change is visible"));
    assert!(items.contains("FIXTURE_DONE"));
    assert!(!items.contains("untrusted echo"));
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
    let chat = Transcript::new(Sink {
        provider: Provider::CodexLogin,
        ..test.sink.clone()
    });
    assert!(chat.project(read()).await.is_err());
    let value = test.tool(read()).await.unwrap().unwrap();
    assert!(value.outcome == ToolState::Completed);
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
    assert!(change.await.unwrap().unwrap().outcome == ToolState::Declined);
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
    assert!(change.await.unwrap().unwrap().outcome == ToolState::Failed);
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
        let transcript = Transcript::new(test.sink.clone());
        assert!(!transcript.visible_path(path, false));
        assert!(!transcript.visible_path(path, true));
        let reply = test
            .tool(ProjectTool::ReadFile { path: path.into() })
            .await
            .unwrap()
            .unwrap();
        assert!(reply.outcome == ToolState::Failed);
        assert!(!reply.text.contains("private input"));
    }
    let script = format!(
        r#"test "$(cat demo.txt)" = original && test ! -e alias && test ! -e hard && test ! -e .env && test -z "$OPENAI_API_KEY$ANTHROPIC_API_KEY$MISO_TOKEN$SSH_AUTH_SOCK" && ! cat '{}' && ! cat "$HOME/.codex/auth.json" && echo temporary > demo.txt && echo TEST_OK"#,
        outside.display()
    );
    let run = || ProjectTool::RunCommand {
        command: script.clone(),
    };
    let denied = test.tool(run());
    let first = test.preview().await;
    assert_eq!(
        first.action,
        json!({
            "kind":"command","command":script,"cwd":root,"isolatedCopy":true,"network":false
        })
    );
    test.answer(&first, "deny");
    assert!(denied.await.unwrap().unwrap().outcome == ToolState::Declined);
    let allowed = test.tool(run());
    test.answer(&test.preview().await, "allowOnce");
    let reply = allowed.await.unwrap().unwrap();
    assert!(reply.outcome == ToolState::Completed, "{}", reply.text);
    assert!(!reply.text.contains("private input"));
    let result: Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(reply.exit_code, Some(0));
    assert_eq!(
        reply.summary,
        format!(
            "{}{}",
            result["stdout"].as_str().unwrap(),
            result["stderr"].as_str().unwrap()
        )
    );
    assert_eq!(result["stdout"], "TEST_OK\n");
    assert_eq!(result["exitCode"], 0);
    assert_eq!(result["isolatedCopy"], true);
    assert_eq!(result["network"], false);
    assert_eq!(result["writesPersist"], false);
    assert_eq!(result["timeoutMs"], 120_000);
    assert_eq!(result["sources"]["files"], 1);
    assert_eq!(
        fs::read_to_string(root.join("demo.txt")).unwrap(),
        "original"
    );
}

#[tokio::test]
async fn tests_use_snapshot_dependencies_and_never_connect_to_a_host_listener() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let test = Fixture::new(tmp.path()).await;
    let root = &test.sink.folder;
    let modules = root.join("node_modules/sample");
    fs::create_dir_all(&modules).unwrap();
    fs::write(modules.join("index.js"), "module.exports = 42").unwrap();
    fs::write(root.join("check"), "#!/bin/sh\nexec node verify.cjs\n").unwrap();
    fs::set_permissions(root.join("check"), fs::Permissions::from_mode(0o755)).unwrap();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    fs::write(
        root.join("verify.cjs"),
        r#"
        const strict = require('node:assert/strict')
        strict.equal(require('sample'), 42)
        strict.equal(process.env.CLAUDE_CONFIG_DIR, undefined)
        strict.equal(process.env.ANTHROPIC_API_KEY, undefined)
        strict.equal(process.env.OPENAI_API_KEY, undefined)
        strict.equal(process.env.MISO_TOKEN, undefined)
        const socket = require('node:net').connect(PORT, '127.0.0.1')
        socket.once('connect', () => process.exit(1))
        socket.once('error', () => console.log('verified offline'))
        socket.setTimeout(2000, () => process.exit(2))
    "#
        .replace("PORT", &port.to_string()),
    )
    .unwrap();
    let running = test.tool(ProjectTool::RunCommand {
        command: "./check".into(),
    });
    let preview = test.preview().await;
    // An approval covers what was copied before the preview was published.
    fs::write(modules.join("index.js"), "module.exports = 0").unwrap();
    test.answer(&preview, "allowOnce");
    let result = running.await.unwrap().unwrap();
    assert!(result.outcome == ToolState::Completed, "{}", result.text);
    assert!(result.text.contains("verified offline"));
    let summary: Value = serde_json::from_str(&result.text).unwrap();
    assert_eq!(summary["sources"]["dependencyFiles"], 1);
    assert!(
        timeout(Duration::from_millis(50), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn invisible_controls_never_reach_command_or_file_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let test = Fixture::new(tmp.path()).await;
    for control in [
        '\n', '\u{ad}', '\u{202e}', '\u{2060}', '\u{2069}', '\u{2028}', '\u{2029}',
    ] {
        for op in [
            ProjectTool::RunCommand {
                command: format!("echo {control}test"),
            },
            ProjectTool::CreateFile {
                path: format!("src{control}.rs"),
                text: "unwanted".into(),
            },
        ] {
            let reply = timeout(Duration::from_secs(2), test.tool(op))
                .await
                .expect("an unreadable preview was sent to the reviewer")
                .unwrap()
                .unwrap();
            assert!(reply.outcome == ToolState::Failed);
        }
    }
}

#[tokio::test]
async fn unchanged_text_needs_a_current_version_and_never_prompts_or_replaces_the_file() {
    use std::os::unix::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let test = Fixture::new(tmp.path()).await;
    let path = test.sink.folder.join("café.txt");
    let text = "hello\n";
    fs::write(&path, text).unwrap();
    let original = path.metadata().unwrap().ino();
    let data = test
        .tool(ProjectTool::ReadFile {
            path: "café.txt".into(),
        })
        .await
        .unwrap()
        .unwrap();
    let file: Value = serde_json::from_str(&data.text).unwrap();
    let version = file["version"].as_str().unwrap();
    for (revision, expected) in [("old", ToolState::Failed), (version, ToolState::Completed)] {
        let reply = timeout(
            Duration::from_secs(2),
            test.tool(ProjectTool::WriteFile {
                path: "café.txt".into(),
                version: revision.into(),
                text: text.into(),
            }),
        )
        .await
        .expect("no change to review")
        .unwrap()
        .unwrap();
        assert!(reply.outcome == expected);
        if expected == ToolState::Completed {
            assert_eq!(
                serde_json::from_str::<Value>(&reply.text).unwrap()["version"],
                version
            );
            assert!(reply.summary.contains("Unchanged"));
        }
        assert_eq!(path.metadata().unwrap().ino(), original);
    }
}
