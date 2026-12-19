//! Exercise the native protocol and sandbox using only temporary profiles.
use super::super::{LoginView, directory, launch::restricted};
use crate::{Event, Interrupted, Peer, Provider, Runtime, Task, codex};
use std::{
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::Notify,
    time::timeout,
};

pub(super) async fn exercise() {
    #[cfg(target_os = "linux")]
    if !Path::new("/usr/bin/bwrap").is_file() && !Path::new("/bin/bwrap").is_file() {
        assert!(
            super::super::linux::platform(
                Path::new("/fixture"),
                Path::new("/home"),
                Path::new("/empty"),
                false,
                Path::new("/login")
            )
            .is_err()
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join("private");
    let cwd = root.join("empty");
    let source = root.join("source");
    for dir in [&home, &cwd, &source] {
        directory(dir).unwrap();
    }
    let login = source.join("mock-login");
    let exe = std::env::current_exe().unwrap();
    fs::write(source.join("config.toml"), "private").unwrap();
    assert!(restricted(&exe, &home, &cwd, false, &login).is_err());
    fs::File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&login)
        .unwrap()
        .write_all(b"sentinel")
        .unwrap();
    fs::set_permissions(&login, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(restricted(&exe, &home, &cwd, false, &login).is_err());
    fs::set_permissions(&login, fs::Permissions::from_mode(0o600)).unwrap();
    let mut saved = None;
    for case in [
        "start",
        "resume",
        "resume-missing",
        "resume-error",
        "resume-wrong-id",
        "resume-signed-out",
        "read-signed-out",
        "read-error",
        "resume-settings-error",
        "expired",
        "stale-auth",
        "account-error",
        "logged-out",
        "api-key",
        "unlisted",
        "executor",
        "tool",
        "interrupt",
        "cancel",
    ] {
        let session = case.starts_with("resume").then(|| saved.clone().unwrap());
        let task = seed_turn(&cwd, case, session);
        let view = LoginView::for_home(&home).unwrap();
        let command = restricted(&exe, &home, &cwd, false, &login).unwrap();
        let capture = Capture::default();
        let (mut child, mut peer) = start_peer(command, case, capture.clone()).await;
        let result = timeout(
            Duration::from_secs(4),
            run_turn(&capture, &mut peer, &task, case),
        )
        .await
        .unwrap();
        drop(peer.input);
        assert!(
            timeout(Duration::from_secs(3), child.wait())
                .await
                .unwrap()
                .unwrap()
                .success()
        );

        drop(view);
        let target = home.join(".codex/auth.json");
        assert_eq!(
            target.symlink_metadata().unwrap_err().kind(),
            std::io::ErrorKind::NotFound,
            "{case}"
        );
        assert_eq!(fs::read(&login).unwrap(), b"sentinel");
        if case == "start" {
            saved = capture.session.lock().unwrap().clone();
            assert_eq!(saved.as_deref(), Some("fixture"));
        }
        check_result(&capture.text.lock().unwrap(), case, result);
    }
    fs::write(home.join(".codex/hooks.json"), "{}").unwrap();
    assert!(restricted(&exe, &home, &cwd, false, &login).is_err());
}

#[derive(Clone, Default)]
struct Capture {
    text: Arc<Mutex<String>>,
    session: Arc<Mutex<Option<String>>>,
    visible: Arc<Notify>,
}

impl Runtime for Capture {
    fn emit(&mut self, event: Event) -> anyhow::Result<()> {
        match event {
            Event::Session(id) => *self.session.lock().unwrap() = Some(id),
            Event::Text(text) => {
                self.text.lock().unwrap().push_str(&text);
                self.visible.notify_one();
            }
            _ => panic!("Unexpected native output"),
        }
        Ok(())
    }
}

fn seed_turn(cwd: &Path, case: &str, session: Option<String>) -> Task {
    Task {
        prompt: "test message".into(),
        session,
        cwd: cwd.to_owned(),
        edit: false,
        provider: Provider::CodexLogin,
        effort: None,
        image_urls: vec![],
        model: match case {
            "resume" => Some("other".into()),
            "unlisted" => Some("unknown".into()),
            _ => None,
        },
    }
}

async fn start_peer(mut command: Command, case: &str, capture: Capture) -> (Child, Peer) {
    let mut child = command
        .args([
            "--ignored",
            "--exact",
            "native_codex::tests::scripted_peer",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("LIL_TEST_SCENARIO", case)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    timeout(Duration::from_secs(4), async {
        loop {
            let mut line = String::new();
            assert_ne!(
                reader.read_line(&mut line).await.unwrap(),
                0,
                "Fixture startup failed: {case}"
            );
            if line.trim() == "ready" {
                break;
            }
        }
    })
    .await
    .unwrap();
    let peer = Peer {
        provider: Provider::CodexLogin,
        filter: Default::default(),
        metadata: Default::default(),
        buffer: Vec::new(),
        input: child.stdin.take().unwrap(),
        reader,
        output: Box::new(capture),
        visible: false,
    };
    (child, peer)
}

async fn run_turn(
    capture: &Capture,
    peer: &mut Peer,
    task: &Task,
    case: &str,
) -> anyhow::Result<()> {
    if case != "cancel" {
        return codex::run(peer, task).await;
    }
    // Cancel only after the runtime has accepted the first text delta.
    tokio::select! {
        result = codex::run(peer, task) => panic!("premature completion: {result:?}"),
        _ = capture.visible.notified() => Err(Interrupted.into()),
    }
}

fn check_result(text: &str, case: &str, result: anyhow::Result<()>) {
    match case {
        "account-error" | "resume-error" | "resume-wrong-id" => {
            use crate::Outcome;
            assert_eq!(
                Outcome::provider_error(result.unwrap_err()),
                Outcome::Failed("worker_failed")
            );
            assert!(text.is_empty());
        }
        "start" | "resume" | "stale-auth" => {
            result.unwrap();
            assert_eq!(text, "hello world");
        }
        "cancel" | "interrupt" => {
            assert!(result.unwrap_err().is::<Interrupted>());
            assert_eq!(
                text,
                if case == "cancel" {
                    "hello"
                } else {
                    "hello world"
                }
            );
        }
        _ => {
            assert_eq!(
                result.unwrap_err().to_string(),
                match case {
                    "logged-out" | "api-key" | "expired" | "read-signed-out"
                    | "resume-signed-out" => "reauth_required",
                    "resume-missing" => "resume_unavailable",
                    "unlisted" => "model_unavailable",
                    _ => "sandbox_unavailable",
                },
                "{case}"
            );
            assert!(text.is_empty());
        }
    }
}
