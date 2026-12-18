//! Drive the public adapter interface without a server, database or account.
//! CLI integration tests reuse these same scripted provider peers.
use anyhow::Result;
use futures_util::{
    future::BoxFuture,
    stream::{self, BoxStream},
};
use lil_code_agents::{
    Delivery, Event, Interrupted, Outcome, Provider, Providers, Runtime, Task, run,
};
use lil_code_protocol::{InteractionEvent, QuestionAnswer, QuestionField};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::oneshot, time::timeout};
use zeroize::Zeroizing;

const SAMPLE: &str = "local-synthetic-test-key";
fn key() -> Arc<Zeroizing<String>> {
    Arc::new(Zeroizing::new(SAMPLE.into()))
}

#[derive(Default)]
struct Report {
    session: Option<String>,
    text: String,
    tools: Vec<String>,
    activity: Vec<InteractionEvent>,
    prompts: Vec<(String, Option<String>)>,
    approvals: Vec<Value>,
    questions: Vec<QuestionField>,
    late_decision: Option<oneshot::Sender<()>>,
}

#[derive(Clone, Default)]
struct Observer {
    report: Arc<Mutex<Report>>,
    steer: bool,
    stale: bool,
    defer: bool,
}

impl Observer {
    // Hold the decision open until the provider replaces or withdraws it.
    fn defer_decision(&self) -> Option<oneshot::Receiver<()>> {
        self.defer.then(|| {
            let (sender, receiver) = oneshot::channel();
            let mut report = self.report.lock().unwrap();
            assert!(report.late_decision.replace(sender).is_none());
            receiver
        })
    }
}

impl Runtime for Observer {
    fn emit(&mut self, event: Event) -> Result<()> {
        let mut report = self.report.lock().unwrap();
        match event {
            Event::Session(id) => assert!(report.session.replace(id).is_none()),
            Event::Text(_) if self.stale => return Err(Interrupted.into()),
            Event::Text(chunk) => {
                if let Some(sender) = &report.late_decision {
                    assert!(sender.is_closed(), "Decision still live after withdrawal");
                }
                report.text.push_str(&chunk);
            }
            Event::Tool(result) => report.tools.push(result),
            Event::Activity(event) => report.activity.push(event),
            Event::Steered { id, prompt } => report.prompts.push((id, prompt)),
        }
        Ok(())
    }

    fn approve(&self, action: Value) -> BoxFuture<'static, Result<bool>> {
        let report = self.report.clone();
        let held = self.defer_decision();
        Box::pin(async move {
            if let Some(wait) = held {
                wait.await?;
            }
            report.lock().unwrap().approvals.push(action);
            Ok(true)
        })
    }

    fn ask(
        &self,
        fields: Vec<QuestionField>,
        _wait_ms: Option<u64>,
    ) -> BoxFuture<'static, Result<Option<Vec<QuestionAnswer>>>> {
        let report = self.report.clone();
        let held = self.defer_decision();
        Box::pin(async move {
            if let Some(wait) = held {
                wait.await?;
            }
            report.lock().unwrap().questions = fields;
            let answers = [("1", "Brief"), ("2", "Sample")].map(|(id, value)| QuestionAnswer {
                field_id: id.into(),
                value: value.into(),
            });
            Ok(Some(answers.into()))
        })
    }

    fn steering(&self) -> BoxStream<'static, Result<Delivery>> {
        if !self.steer {
            return Box::pin(stream::empty());
        }
        // The stream ends before the provider sends its final response.
        let items = [("a", SAMPLE), ("b", "reject"), ("c", "finish")];
        Box::pin(stream::iter(items.map(|(id, prompt)| {
            Ok(Delivery {
                id: id.into(),
                prompt: prompt.into(),
            })
        })))
    }
}

struct Fixture {
    _root: tempfile::TempDir,
    profile: PathBuf,
    checkout: PathBuf,
    thread: String,
    providers: Providers,
}

impl Fixture {
    fn new() -> Option<Self> {
        let sandbox = if cfg!(target_os = "macos") {
            Path::new("/usr/bin/sandbox-exec").is_file()
        } else {
            Path::new("/usr/bin/bwrap").is_file() || Path::new("/bin/bwrap").is_file()
        };
        let node = ["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]
            .iter()
            .any(|p| Path::new(p).is_file());
        if !sandbox || !node {
            eprintln!("Skipping scripted peer. Requires Node and sandbox-exec or Bubblewrap.");
            return None;
        }
        let root = tempfile::tempdir().unwrap();
        let base = root.path().canonicalize().unwrap();
        let profile = base.join("profile");
        fs::DirBuilder::new().mode(0o700).create(&profile).unwrap();
        let checkout = base.join("checkout");
        fs::create_dir(&checkout).unwrap();
        fs::write(checkout.join("private.txt"), "checkout marker").unwrap();
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let peers = here.join("tests/fixtures");
        Some(Self {
            _root: root,
            profile,
            checkout,
            thread: uuid::Uuid::new_v4().to_string(),
            providers: Providers {
                codex: Some(peers.join("codex.mjs")),
                opencode: Some(peers.join("opencode.mjs")),
                claude: Some(peers.join("claude.mjs")),
                ..Providers::default()
            },
        })
    }

    fn task(&self, provider: Provider, prompt: &str) -> Task {
        Task {
            prompt: prompt.into(),
            image_urls: vec![],
            cwd: self.checkout.clone(),
            edit: false,
            session: None,
            model: match provider {
                Provider::OpenCode(_) => Some("openai/test".into()),
                Provider::ClaudeLogin => Some("haiku".into()),
                _ => None,
            },
            effort: None,
            provider,
        }
    }

    async fn turn(&self, task: Task, expected: Outcome) -> Report {
        let observer = Observer {
            steer: task.prompt == "wait",
            stale: task.prompt == "stale-runtime",
            defer: matches!(task.prompt.as_str(), "amended" | "question-withdrawn"),
            ..Default::default()
        };
        let result = timeout(
            Duration::from_secs(10),
            run(
                &self.providers,
                &self.profile,
                &self.thread,
                task,
                observer.clone(),
            ),
        )
        .await
        .unwrap();
        assert_eq!(result, expected);
        Arc::into_inner(observer.report)
            .unwrap()
            .into_inner()
            .unwrap()
    }
}

#[tokio::test]
async fn codex_exposes_only_filtered_activity_and_public_question_fields() {
    let Some(f) = Fixture::new() else { return };
    let task = f.task(Provider::CodexKey(key()), "question");
    let report = f.turn(task, Outcome::Completed).await;
    assert_eq!(report.tools, ["Tool\nbefore [redacted]"]);
    assert_eq!(report.text, " after");
    assert_eq!(report.questions.len(), 2);
    assert_eq!(report.questions[0].field_id, "1");
    assert_eq!(report.questions[1].field_id, "2");
    assert_eq!(report.activity.len(), 5);
    let visible = serde_json::to_string(&(report.questions, report.activity)).unwrap();
    for hidden in [SAMPLE, "private-field", "private-call", "WRONG"] {
        assert!(!visible.contains(hidden));
    }
    let mut resume = f.task(Provider::CodexKey(key()), "resume-check");
    resume.session = report.session;
    assert_eq!(f.turn(resume, Outcome::Completed).await.text, "resumed");
}

#[tokio::test]
async fn codex_steering_only_echoes_the_matching_acknowledged_prompt() {
    let Some(f) = Fixture::new() else { return };
    let task = f.task(Provider::CodexKey(key()), "wait");
    let report = f.turn(task, Outcome::Completed).await;
    assert_eq!(report.text, "waitingfinish");
    assert_eq!(
        report.prompts,
        [
            ("a".into(), None),
            ("b".into(), None),
            ("c".into(), Some("finish".into())),
        ]
    );
}

#[tokio::test]
async fn only_single_use_edit_requests_reach_the_approval_callback() {
    let Some(f) = Fixture::new() else { return };
    for (provider, prompt, accepted, denied) in [
        (Provider::CodexKey(key()), "ask", "accept", "decline"),
        (Provider::OpenCode(key()), "approve", "approved", "denied"),
    ] {
        let read = f
            .turn(f.task(provider.clone(), prompt), Outcome::Completed)
            .await;
        assert_eq!(read.text, denied);
        assert!(read.approvals.is_empty());
        let mut task = f.task(provider, prompt);
        task.edit = true;
        let edit = f.turn(task, Outcome::Completed).await;
        assert_eq!(edit.text, accepted);
        assert_eq!(edit.approvals.len(), 1);
        assert_eq!(edit.approvals[0]["scope"], "once");
        assert_eq!(edit.approvals[0]["command"], "make test");
    }
    let mut task = f.task(Provider::OpenCode(key()), "permanent");
    task.edit = true;
    let invalid = f.turn(task, Outcome::Completed).await;
    assert_eq!(invalid.text, "denied");
    assert!(invalid.approvals.is_empty());
}

#[tokio::test]
async fn provider_withdrawals_release_decisions_before_further_output() {
    let Some(f) = Fixture::new() else { return };
    for (provider, prompt, reply) in [
        (Provider::OpenCode(key()), "amended", "denied"),
        (Provider::CodexKey(key()), "question-withdrawn", "withdrawn"),
    ] {
        let mut task = f.task(provider, prompt);
        task.edit = true;
        let report = f.turn(task, Outcome::Completed).await;
        assert_eq!(report.text, reply);
        assert!(report.late_decision.unwrap().send(()).is_err());
    }
}

#[tokio::test]
async fn only_success_flushes_a_partial_key_and_runtime_interruptions_stop_output() {
    let Some(f) = Fixture::new() else { return };
    for provider in [Provider::CodexKey(key()), Provider::OpenCode(key())] {
        let task = f.task(provider.clone(), "split");
        let report = f.turn(task, Outcome::Completed).await;
        assert_eq!(report.text, "before [redacted] after");
        let stale = f.task(provider, "stale-runtime");
        assert!(f.turn(stale, Outcome::Interrupted).await.text.is_empty());
    }
    let prefix = f.task(Provider::OpenCode(key()), "local-synthetic-");
    assert_eq!(
        f.turn(prefix, Outcome::Completed).await.text,
        "echo: local-synthetic-"
    );
    let quota = f.task(Provider::OpenCode(key()), "partial-quota");
    assert_eq!(
        f.turn(quota, Outcome::Failed("usage_limit")).await.text,
        "partial"
    );
    let eof = f.task(Provider::CodexKey(key()), "lost-stream");
    assert_eq!(
        f.turn(eof, Outcome::Interrupted).await.text,
        "kept before disconnect"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn claude_uses_an_empty_checkout_and_a_private_replay_marker() {
    let Some(f) = Fixture::new() else { return };
    let task = f.task(Provider::ClaudeLogin, "hello");
    let report = f.turn(task, Outcome::Completed).await;
    assert_eq!(report.text, "Hello 🚀!");
    assert_eq!(report.session.as_deref(), Some("claude-replay-v1"));
    assert!(report.tools.is_empty() && report.activity.is_empty());
    let mut edit = f.task(Provider::ClaudeLogin, "hello");
    edit.edit = true;
    let blocked = f.turn(edit, Outcome::Failed("sandbox_unavailable")).await;
    assert!(blocked.session.is_none() && blocked.text.is_empty());
}
