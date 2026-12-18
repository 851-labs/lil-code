//! Exercise the native protocol and sandbox using only temporary profiles.
use super::super::{directory, launch::restricted};
use crate::{
    App,
    db::Db,
    uid,
    worker::{Filter, Interrupted, Peer, Providers, Sink, Task, Transcript, codex},
};
use lil_code_protocol::{Item, Status, Thread, Turn};
use serde_json::json;
use std::{
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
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
    let db = Db::open(&root.join("db"), "synthetic profile only").unwrap();
    let owner = db.id();
    let app = App::new(db, Providers::default(), None, [0; 32]);
    let thread_id = uid();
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
        let (thread, task) = seed_turn(&app, &thread_id, &owner, &cwd, case);
        let turn_id = thread.turn_id.clone();
        let command = restricted(&exe, &home, &cwd, false, &login).unwrap();
        let (mut child, mut peer) = start_peer(command, case, &app, thread, &cwd).await;
        let result = timeout(
            Duration::from_secs(4),
            run_turn(&app, &turn_id, &mut peer, &task, case),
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

        check_result(&app, &turn_id, case, result);
    }
    fs::write(home.join(".codex/hooks.json"), "{}").unwrap();
    assert!(restricted(&exe, &home, &cwd, false, &login).is_err());
}

fn seed_turn(
    app: &Arc<App>,
    thread_id: &str,
    owner: &str,
    cwd: &Path,
    case: &str,
) -> (Thread, Task) {
    let thread: Thread = serde_json::from_value(json!({
        "threadId": thread_id,
        "projectId": "p",
        "ownerId": owner,
        "turnId": uid(),
        "title": "Sample",
        "agent": "codex",
        "location": {"kind": "local"},
        "access": "read",
        "status": "running",
        "updatedAt": 0
    }))
    .unwrap();
    let turn = Turn {
        thread_id: thread_id.to_owned(),
        owner_id: owner.to_owned(),
        turn_id: thread.turn_id.clone(),
        number: 1,
        status: Status::Running,
        error: None,
    };
    let session = {
        let db = app.lock().unwrap();
        db.put("thread", thread_id, &thread).unwrap();
        db.put("turn", &thread.turn_id, &turn).unwrap();
        case.starts_with("resume")
            .then(|| db.local::<String>("session", thread_id).unwrap().unwrap())
    };
    let task = Task {
        prompt: "test message".into(),
        session,
        cwd: cwd.to_owned(),
        edit: false,
        provider: crate::worker::Provider::CodexLogin,
        effort: None,
        image_urls: vec![],
        model: match case {
            "resume" => Some("other".into()),
            "unlisted" => Some("unknown".into()),
            _ => None,
        },
    };

    (thread, task)
}

async fn start_peer(
    mut command: Command,
    case: &str,
    app: &Arc<App>,
    thread: Thread,
    cwd: &Path,
) -> (Child, Peer) {
    let mut child = command
        .args([
            "--ignored",
            "--exact",
            "worker::native_codex::tests::scripted_peer",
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
        provider: crate::worker::Provider::CodexLogin,
        filter: Filter::default(),
        metadata: Default::default(),
        buffer: Vec::new(),
        input: child.stdin.take().unwrap(),
        reader,
        output: Transcript {
            sink: Sink {
                app: app.clone(),
                thread,
                folder: cwd.to_owned(),
            },
            tail: None,
            position: 1,
            bytes: 0,
        },
    };

    (child, peer)
}

async fn run_turn(
    app: &App,
    turn_id: &str,
    peer: &mut Peer,
    task: &Task,
    case: &str,
) -> anyhow::Result<()> {
    if case != "cancel" {
        return codex::run(peer, task).await;
    }
    // Cancel after the first delta has actually committed.
    let mut bus = app.bus.subscribe();
    let mut run = Box::pin(codex::run(peer, task));
    loop {
        tokio::select! {
            result = &mut run => panic!("premature completion: {result:?}"),
            _ = bus.recv() => {
                let history = app.lock().unwrap().list::<Item>("item").unwrap();
                if history.iter().any(|item| item.turn_id == turn_id) {
                    drop(run);
                    return Err(Interrupted.into());
                }
            }
        }
    }
}

fn check_result(app: &App, turn_id: &str, case: &str, result: anyhow::Result<()>) {
    let history = app.lock().unwrap().list::<Item>("item").unwrap();
    let messages = history
        .iter()
        .filter(|i| i.turn_id == turn_id)
        .map(|item| item.text.as_str())
        .collect::<Vec<_>>();
    match case {
        "account-error" | "resume-error" | "resume-wrong-id" => {
            use crate::worker::Outcome;
            assert_eq!(
                Outcome::provider_error(result.unwrap_err()),
                Outcome::Failed("worker_failed")
            );
            assert!(messages.is_empty());
        }
        "start" | "resume" | "stale-auth" => {
            result.unwrap();
            assert_eq!(messages, ["hello world"]);
        }
        "cancel" | "interrupt" => {
            assert!(result.unwrap_err().is::<Interrupted>());
            assert_eq!(
                messages,
                [if case == "cancel" {
                    "hello"
                } else {
                    "hello world"
                }]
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
            assert!(messages.is_empty());
        }
    }
}
