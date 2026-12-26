//! Real restricted subprocess and pipes. The peer has no network or login.
use super::scripted_peer_available;
use crate::{
    Event, ProjectResult, ProjectTool, Provider, Providers, Runtime, Task,
    claude::{PROJECT_REPLAY, REPLAY, Session, launch::SignIn},
};
use anyhow::Result;
use futures_util::future::BoxFuture;
use miso_protocol::{Access, ReasoningEffort, ToolState};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Notify, time::timeout};

#[derive(Clone, Default)]
struct Output {
    events: Arc<Mutex<Vec<String>>>,
    decision: Option<ToolState>,
    pending: Arc<Notify>,
}

impl Output {
    fn record(&self, event: String) {
        self.events.lock().unwrap().push(event);
    }

    async fn send(&self, session: &mut Session, task: &Task) -> Result<()> {
        timeout(
            Duration::from_secs(15),
            session.turn(task, Box::new(self.clone())),
        )
        .await
        .expect("Claude peer stalled")
    }
}

impl Runtime for Output {
    fn emit(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Session(id) | Event::Text(id) | Event::Codex(_, _, id) => self.record(id),
            Event::Entry(
                _,
                miso_protocol::EntryContent::Tool {
                    output: Some(text), ..
                },
            ) => self.record(text),
            Event::Entry(..) => {}
            Event::Steered { .. } => panic!("unexpected steering"),
        }
        Ok(())
    }

    fn project(&self, tool: ProjectTool) -> BoxFuture<'static, Result<ProjectResult>> {
        let outcome = match tool {
            ProjectTool::ReadFile { path } if path == "note" => {
                self.record("read".into());
                ToolState::Completed
            }
            ProjectTool::CreateFile { path, text } if path == "note" && text == "draft" => {
                let Some(decision) = self.decision else {
                    let pending = self.pending.clone();
                    return Box::pin(async move {
                        pending.notify_one();
                        std::future::pending().await
                    });
                };
                self.record("create".into());
                decision
            }
            _ => panic!("unexpected project operation"),
        };
        Box::pin(async move {
            Ok(ProjectResult {
                outcome,
                text: "host reply".into(),
                exit_code: None,
                lines: None,
                summary: "summary".into(),
            })
        })
    }
}

fn request(access: Access, prompt: &str) -> Task {
    Task {
        prompt: prompt.into(),
        image_urls: vec![],
        cwd: Default::default(),
        access,
        session: None,
        model: Some("haiku".into()),
        effort: Some(ReasoningEffort::Low),
        provider: if access == Access::None {
            Provider::ClaudeLogin
        } else {
            Provider::ClaudeProject
        },
    }
}

async fn start(base: &Path, task: &Task) -> Session {
    let script = base.join("stream.mjs");
    fs::write(&script, include_str!("session.mjs")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let providers = Providers {
        claude: Some(script),
        ..Default::default()
    };
    Session::start(&providers, task, base).await.unwrap()
}

#[tokio::test]
async fn same_stream_new_runtime_and_private_session_per_conversation() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut task = request(Access::None, "first");
    let mut session = start(tmp.path(), &task).await;
    let first = Output::default();
    first.send(&mut session, &task).await.unwrap();
    assert!(session.alive());
    assert_eq!(Arc::strong_count(&first.events), 1);
    task.session = Some(REPLAY.into());
    task.prompt = "next".into();
    let second = Output::default();
    second.send(&mut session, &task).await.unwrap();
    assert_eq!(*first.events.lock().unwrap(), [REPLAY, "1:first"]);
    assert_eq!(*second.events.lock().unwrap(), [REPLAY, "2:next"]);

    let other = start(tmp.path(), &task).await;
    assert_ne!(session.id, other.id);
    drop((session, other));
    assert_eq!(tmp.path().read_dir().unwrap().count(), 1);
}

#[tokio::test]
async fn late_output_retires_the_worker_after_the_completed_turn() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut task = request(Access::None, "trailing");
    let mut session = start(tmp.path(), &task).await;
    let first = Output::default();
    first.send(&mut session, &task).await.unwrap();
    assert_eq!(*first.events.lock().unwrap(), [REPLAY, "1:trailing"]);
    assert!(!session.alive());
    task.session = Some(REPLAY.into());
    let next = Output::default();
    assert!(next.send(&mut session, &task).await.is_err());
    assert!(next.events.lock().unwrap().is_empty());
}

#[test]
fn an_organization_alone_does_not_identify_a_keychain_user() {
    let mut fields = json!({"loggedIn":true, "authMethod":"claude.ai", "orgId":"fixture"});
    for user in [json!(null), json!(" "), json!("fixture-user")] {
        fields["userId"] = user;
        let login: SignIn = serde_json::from_value(fields.clone()).unwrap();
        assert!(login.reusable(false));
        assert_eq!(
            login.reusable(true),
            !cfg!(target_os = "macos") || fields["userId"] == "fixture-user"
        );
    }
}

#[tokio::test]
async fn warm_prompt_rechecks_sign_in_and_rejects_identity_changes_or_api_auth() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    for (original, replacement) in [
        ("claude.ai", "api_key"),
        ("fixture-user", "another-user"),
        ("fixture-account", "another-account"),
        ("fixture-uuid", "another-uuid"),
        ("fixture@example.invalid", "other@example.invalid"),
        ("fixture-org", "another-org"),
        (r#""fixture-user""#, "null"),
    ] {
        let mut task = request(Access::None, "first");
        let mut session = start(tmp.path(), &task).await;
        let output = Output::default();
        output.send(&mut session, &task).await.unwrap();
        fs::write(
            tmp.path().join("stream.mjs"),
            include_str!("session.mjs").replace(original, replacement),
        )
        .unwrap();
        task.session = Some(REPLAY.into());
        let error = output.send(&mut session, &task).await.unwrap_err();
        assert_eq!(error.to_string(), "reauth_required");
        assert!(!session.alive());
        assert_eq!(*output.events.lock().unwrap(), [REPLAY, "1:first"]);
    }
}

#[tokio::test]
async fn warm_turns_require_a_matching_init_before_output() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    for prompt in ["wrong-session", "missing-init"] {
        let mut task = request(Access::None, "first");
        let mut session = start(tmp.path(), &task).await;
        let output = Output::default();
        output.send(&mut session, &task).await.unwrap();
        task.session = Some(REPLAY.into());
        task.prompt = prompt.into();
        let err = output.send(&mut session, &task).await.unwrap_err();
        assert_eq!(err.to_string(), "Unexpected Claude session");
        assert!(!session.alive());
        assert_eq!(*output.events.lock().unwrap(), [REPLAY, "1:first", REPLAY]);
    }
}

#[tokio::test]
async fn project_worker_cannot_lose_its_marker_or_retain_rights_after_downgrade() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    for (access, marker) in [
        (Access::Edit, None),
        (Access::Edit, Some(REPLAY)),
        (Access::Read, Some(PROJECT_REPLAY)),
        (Access::None, Some(REPLAY)),
    ] {
        let task = request(Access::Edit, "first");
        let mut session = start(tmp.path(), &task).await;
        Output::default().send(&mut session, &task).await.unwrap();
        let mut next = request(access, "pending");
        next.session = marker.map(str::to_owned);
        let output = Output::default();
        let err = output.send(&mut session, &next).await.unwrap_err();
        assert_eq!(err.to_string(), "resume_unavailable");
        assert!(!session.alive());
        assert!(output.events.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn project_handshake_survives_but_tool_use_ids_cannot_be_replayed() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut task = request(Access::Read, "first");
    let mut session = start(tmp.path(), &task).await;
    let output = Output::default();
    output.send(&mut session, &task).await.unwrap();
    task.session = Some(PROJECT_REPLAY.into());
    task.prompt = "second".into();
    output.send(&mut session, &task).await.unwrap();
    task.prompt = "replayed".into();
    let err = output.send(&mut session, &task).await.unwrap_err();
    assert_eq!(err.to_string(), "Repeated Claude tool use");
    assert!(!session.alive());
    assert_eq!(
        *output.events.lock().unwrap(),
        [
            PROJECT_REPLAY,
            "read",
            "summary",
            "1:first",
            PROJECT_REPLAY,
            "read",
            "summary",
            "2:second",
            PROJECT_REPLAY
        ]
    );
}

#[tokio::test]
async fn identical_warm_edits_need_independent_decisions() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut task = request(Access::Edit, "allow");
    let mut session = start(tmp.path(), &task).await;
    for (prompt, decision, answer) in [
        ("allow", ToolState::Completed, "1:allow"),
        ("deny", ToolState::Declined, "2:deny"),
    ] {
        let output = Output {
            decision: Some(decision),
            ..Default::default()
        };
        task.prompt = prompt.into();
        output.send(&mut session, &task).await.unwrap();
        assert_eq!(
            *output.events.lock().unwrap(),
            [PROJECT_REPLAY, "create", "summary", answer]
        );
        task.session = Some(PROJECT_REPLAY.into());
    }
}

#[tokio::test]
async fn cancelling_a_warm_tool_drops_the_approval_and_invalidates_the_worker() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut task = request(Access::Edit, "first");
    let mut session = start(tmp.path(), &task).await;
    let output = Output::default();
    output.send(&mut session, &task).await.unwrap();
    task.prompt = "pending".into();
    task.session = Some(PROJECT_REPLAY.into());
    tokio::select! {
        result = output.send(&mut session, &task) => panic!("premature reply {result:?}"),
        _ = output.pending.notified() => {}
    }
    assert_eq!(Arc::strong_count(&output.pending), 1);
    assert!(!session.alive());
    assert!(output.send(&mut session, &task).await.is_err());
    assert_eq!(
        *output.events.lock().unwrap(),
        [PROJECT_REPLAY, "read", "summary", "1:first", PROJECT_REPLAY]
    );
}
