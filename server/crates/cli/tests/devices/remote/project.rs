//! Two real HTTP owners, a real Iroh connection and an offline CLI fixture.
//! Only synthetic placeholders exist beneath each temporary HOME.
use super::*;
use std::{
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::PathBuf,
};

fn fixture(root: &Path, agent: &str) -> PathBuf {
    // Linux checks all ancestors of the native login up to and including
    // the synthetic home. Some build environments use a group-writable umask.
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let path = root.join("provider");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/subscription.rs");
    assert!(
        std::process::Command::new("rustc")
            .args(["--edition=2024"])
            .arg(source)
            .arg("-o")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let login = match agent {
        "codex" => root.join(".codex/auth.json"),
        "claude" => root.join(".local/share/miso/claude/.credentials.json"),
        _ => unreachable!(),
    };
    let dir = login.parent().unwrap();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .unwrap();
    fs::write(&login, b"{}").unwrap();
    fs::set_permissions(login, fs::Permissions::from_mode(0o600)).unwrap();
    path
}

fn repository(path: &Path) {
    fs::create_dir(path).unwrap();
    fs::write(path.join("demo.txt"), "initial\n").unwrap();
    fs::write(
        path.join("demo.test.mjs"),
        include_str!("../../fixtures/demo.test.mjs"),
    )
    .unwrap();
    for args in [
        &["init", "-q", "--template=", "--initial-branch=main"][..],
        &["add", "demo.txt", "demo.test.mjs"],
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "base",
        ],
    ] {
        assert!(
            std::process::Command::new("/usr/bin/git")
                .current_dir(path)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args(["-c", "core.hooksPath=/dev/null"])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
}

async fn state(host: &Device, receipt: &Value, target: &str) -> Value {
    let result = host
        .until(
            "thread.read",
            json!({"threadId":receipt["threadId"]}),
            |s| {
                let status = s["thread"]["status"].as_str().unwrap();
                s["thread"]["turnId"] == receipt["turnId"]
                    && (status == target || !matches!(status, "waiting" | "running" | "stopping"))
            },
        )
        .await;
    assert_eq!(result["thread"]["status"], target, "{result}");
    result
}

async fn exercise(agent: &str) {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let peer_home = tempdir().unwrap();
    let binary = fixture(&root, agent);
    let flag = format!("--{agent}");
    let options = [
        flag.as_str(),
        binary.to_str().unwrap(),
        "--provider-network",
    ];
    let host = Device::configured(&root, "host", &options).await;
    let controller = Device::start(peer_home.path(), "controller").await;
    let hello = host.ok("server.hello", json!({})).await;
    let capabilities = hello["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("conversationAccess")));
    assert!(!capabilities.contains(&json!(format!("{agent}SubscriptionProjects"))));
    controller.join(&host.invite("invite").await).await;
    let project = root.join("project");
    repository(&project);
    let id = host
        .ok(
            "project.register",
            json!({"requestId":"register","path":project,"trusted":true}),
        )
        .await["projectId"]
        .clone();
    let account = bind_subscription(&host, agent).await;
    let account_id = &account["accountId"];
    for (mode, access) in [("chat", "read"), ("project", "edit")] {
        let input = json!({"requestId":mode,"ownerId":host.id,"projectId":id,"agent":agent,
            "accountId":account_id,"prompt":"must not start","access":access,"subscriptionMode":mode});
        rejected(
            &controller,
            START,
            &input,
            StatusCode::BAD_REQUEST,
            "invalid_params",
        )
        .await;
    }
    assert_eq!(
        host.ok("thread.list", json!({})).await["threads"],
        json!([])
    );
    let input = json!({"requestId":"controller-start","ownerId":host.id,"projectId":id,
        "accountId":account_id,"prompt":"make change","access":"edit",
        "location":{"kind":"newWorktree","base":"HEAD"}});
    let first = controller.ok(START, input.clone()).await;
    assert_eq!(controller.ok(START, input.clone()).await, first);
    let mut changed = input.clone();
    changed["access"] = json!("read");
    rejected(
        &controller,
        START,
        &changed,
        StatusCode::CONFLICT,
        "request_conflict",
    )
    .await;
    let thread = &first["threadId"];
    let list = json!({"ownerId":host.id,"threadId":thread});
    let mut previous = Value::Null;
    for (n, kind, decision) in [
        (1, "fileChange", "deny"),
        (2, "fileChange", "allowOnce"),
        (3, "command", "allowOnce"),
    ] {
        let live = state(&host, &first, "waiting").await;
        assert_eq!(live["entries"][1]["text"], "Working ");
        let action = &live["pending"][0];
        assert_eq!(action["action"]["kind"], kind);
        assert_eq!(action["scope"], "once");
        assert_ne!(action["approvalId"], previous);
        previous = action["approvalId"].clone();
        assert_eq!(
            controller.ok(LIST, list.clone()).await["pending"],
            live["pending"]
        );
        let answer = json!({"ownerId":host.id,"threadId":thread,"turnId":first["turnId"],
            "requestId":format!("answer-{n}"),"approvalId":previous,"decision":decision});
        assert_eq!(controller.ok(ANSWER, answer.clone()).await["ok"], true);
        assert_eq!(controller.ok(ANSWER, answer).await["ok"], true);
    }
    let finished = state(&host, &first, "completed").await;
    assert_eq!(finished["thread"]["agent"], agent);
    assert_eq!(finished["thread"]["accountId"], *account_id);
    assert_eq!(finished["thread"]["access"], "edit");
    assert!(
        finished["entries"]
            .to_string()
            .contains("the approved change is visible")
    );
    assert!(finished["entries"].to_string().contains("FIXTURE_DONE"));
    assert!(!finished["entries"].to_string().contains("untrusted echo"));
    let tools: Vec<_> = finished["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "tool")
        .collect();
    assert!(tools.iter().any(|e|e["state"]=="declined" && e["call"]==json!({"type":"edit","created":true,"path":"denied.txt","added":null,"removed":null})));
    assert!(tools.iter().any(|e| e["state"] == "completed"
        && e["call"]
            == json!({"type":"edit","created":false,"path":"demo.txt","added":1,"removed":1})));
    let command = tools
        .iter()
        .find(|e| e["call"]["type"] == "command")
        .unwrap();
    assert_eq!(
        command["call"],
        json!({"type":"command","command":"node --test demo.test.mjs","exitCode":0})
    );
    assert!(
        command["output"]
            .as_str()
            .unwrap()
            .contains("the approved change is visible")
    );
    let worktree = PathBuf::from(finished["thread"]["path"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(worktree.join("demo.txt")).unwrap(),
        "fixed\n"
    );
    assert_eq!(
        fs::read_to_string(project.join("demo.txt")).unwrap(),
        "initial\n"
    );
    assert!(!worktree.join("denied.txt").exists());
    let patch = controller
        .until("changes.diff", first.clone(), |patch| {
            patch["available"] == true
        })
        .await;
    assert!(
        patch["files"][0]["patch"]
            .as_str()
            .unwrap()
            .contains("+fixed")
    );
    // A killed server cannot drop its temporary test copy. The next
    // authenticated owner must retire it without touching the worktree.
    let crash = host
        .ok(
            "turn.start",
            json!({
                "requestId":"test-before-crash","threadId":thread,"prompt":"interrupt a test"
            }),
        )
        .await;
    let waiting = state(&host, &crash, "waiting").await;
    assert_eq!(waiting["pending"][0]["action"]["kind"], "command");
    let copies: Vec<_> = fs::read_dir(root.join("host"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.join("project/demo.txt").is_file())
        .collect();
    assert_eq!(copies.len(), 1);
    let copy = &copies[0];
    assert_eq!(
        fs::read_to_string(copy.join("project/demo.txt")).unwrap(),
        "fixed\n"
    );
    host.stop().await;
    assert!(copy.exists());
    let host = Device::configured(&root, "host", &options).await;
    assert!(!copy.exists(), "abandoned command copy survived restart");
    assert_eq!(
        fs::read_to_string(worktree.join("demo.txt")).unwrap(),
        "fixed\n"
    );
    assert_eq!(
        state(&host, &crash, "interrupted").await["pending"],
        json!([])
    );
    assert_eq!(controller.ok(START, input.clone()).await, first);
    let next=controller.ok(FOLLOW,json!({"requestId":"continue","ownerId":host.id,"threadId":thread,"prompt":"follow up"})).await;
    let resumed = state(&host, &next, "completed").await;
    assert_eq!(resumed["thread"]["accountId"], *account_id);
    assert_eq!(resumed["thread"]["access"], "edit");
    assert!(resumed["entries"].to_string().contains("FOLLOW_OK"));
    assert_eq!(host.ok("changes.diff", first.clone()).await, patch);

    // The CLI fixtures validate both the tools advertised to the model and
    // the result of reading the edited worktree with the narrower permission.
    let read = json!({"requestId":"read-only","ownerId":host.id,"threadId":thread,"expectedHeadTurnId":next["turnId"],
        "prompt":"follow up read-only","access":"read"});
    let narrower = controller.ok(FOLLOW, read.clone()).await;
    let done = state(&host, &narrower, "completed").await;
    assert_eq!(done["thread"]["access"], "read");
    assert_eq!(done["thread"]["path"], json!(worktree));
    let turns = done["turns"].as_array().unwrap();
    assert_eq!(turns.last().unwrap()["access"], "read");
    assert_eq!(turns[turns.len() - 2]["access"], "edit");
    assert_eq!(done["pending"], json!([]));
    assert!(done["entries"].to_string().contains("FOLLOW_OK"));
    assert_eq!(controller.ok(FOLLOW, read.clone()).await, narrower);
    let mut changed = read.clone();
    changed["access"] = json!("edit");
    rejected(
        &controller,
        FOLLOW,
        &changed,
        StatusCode::CONFLICT,
        "request_conflict",
    )
    .await;
    changed["requestId"] = json!("stale-composer");
    rejected(
        &controller,
        FOLLOW,
        &changed,
        StatusCode::CONFLICT,
        "stale_turn",
    )
    .await;
    // A replay of the original edit request must not restore edit permission.
    assert_eq!(controller.ok(START, input).await, first);
    let inherited = controller
        .ok(
            FOLLOW,
            json!({"requestId":"inherit","ownerId":host.id,
            "threadId":thread,"prompt":"follow up read-only"}),
        )
        .await;
    let done = state(&host, &inherited, "completed").await;
    assert_eq!(done["thread"]["access"], "read");
    assert_eq!(done["thread"]["accountId"], *account_id);

    let chat = controller
        .ok(
            FOLLOW,
            json!({"requestId":"text-only","ownerId":host.id,"threadId":thread,
                "expectedHeadTurnId":inherited["turnId"],"access":"none","prompt":"text only"}),
        )
        .await;
    let done = state(&host, &chat, "completed").await;
    assert_eq!(done["thread"]["access"], "none");
    assert!(done["thread"]["path"].is_null());
    assert_eq!(done["thread"]["accountId"], *account_id);
    assert!(done["entries"].to_string().contains("TEXT_ONLY_OK"));
    assert!(
        done["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["turnId"] != chat["turnId"] || item["kind"] != "tool")
    );

    // A local owner can continue the same thread. A paired caller can
    // cancel the pending tool without having to take ownership.
    let cancel = host
        .ok(
            "turn.start",
            json!({"requestId":"cancel-me","threadId":thread,"prompt":"pending","access":"edit",
                "expectedHeadTurnId":chat["turnId"]}),
        )
        .await;
    let pending = state(&host, &cancel, "waiting").await;
    assert_eq!(pending["thread"]["access"], "edit");
    let mut busy = read;
    busy["requestId"] = json!("while-waiting");
    busy["expectedHeadTurnId"] = cancel["turnId"].clone();
    rejected(&controller, FOLLOW, &busy, StatusCode::CONFLICT, "busy").await;
    let unchanged = state(&host, &cancel, "waiting").await;
    assert_eq!(unchanged["thread"]["access"], "edit");
    assert_eq!(unchanged["pending"], pending["pending"]);
    controller.ok(STOP,json!({"ownerId":host.id,"requestId":"cancel","threadId":thread,"turnId":cancel["turnId"]})).await;
    state(&host, &cancel, "cancelled").await;
    assert!(!worktree.join("pending.txt").exists());

    let revoke = controller
        .ok(
            FOLLOW,
            json!({"ownerId":host.id,"requestId":"revoke","threadId":thread,"prompt":"pending"}),
        )
        .await;
    let wait = state(&host, &revoke, "waiting").await;
    host.ok(
        "device.revoke",
        json!({"requestId":"remove","deviceId":controller.id}),
    )
    .await;
    // The prompt is withdrawn without waiting for an answer or the five
    // minute approval deadline. Even the owner can no longer act on it.
    let lost = state(&host, &revoke, "interrupted").await;
    assert_eq!(lost["pending"], json!([]));
    rejected(
        &host,
        "approval.respond",
        &json!({"requestId":"too-late","threadId":thread,"turnId":revoke["turnId"],
        "approvalId":wait["pending"][0]["approvalId"],"decision":"allowOnce"}),
        StatusCode::CONFLICT,
        "stale_approval",
    )
    .await;
    assert!(!worktree.join("pending.txt").exists());
    let unbind = host
        .ok(
            "turn.start",
            json!({
                "requestId":"unbind","threadId":thread,"prompt":"pending"
            }),
        )
        .await;
    state(&host, &unbind, "waiting").await;
    host.ok(
        "account.bind",
        json!({"requestId":"disconnect","accountId":account_id,"connected":false}),
    )
    .await;
    let stopped = state(&host, &unbind, "interrupted").await;
    assert_eq!(stopped["pending"], json!([]));
    assert!(!worktree.join("pending.txt").exists());
    if agent == "codex" {
        rejected(
            &host,
            "account.save",
            &json!({"requestId":"new-method","name":agent,"agent":agent,
            "accountId":account_id,"credential":SAMPLE}),
            StatusCode::CONFLICT,
            "account_mismatch",
        )
        .await;
    }
    rejected(
        &host,
        "turn.start",
        &json!({"requestId":"no-fallback","threadId":thread,"prompt":"follow up"}),
        StatusCode::CONFLICT,
        "reauth_required",
    )
    .await;
    controller.stop().await;
    host.stop().await;
}

#[tokio::test]
async fn codex_subscription_project_across_paired_restart() {
    exercise("codex").await;
}

// The macOS login policy only allows the signed official Claude executable.
// The offline runtime test exercises its adapter without a Keychain grant.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn claude_subscription_project_across_paired_restart() {
    exercise("claude").await;
}
