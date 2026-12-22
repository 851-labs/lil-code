//! Owner diagnostics over real HTTP with a disposable, network-free peer.
//! Neither the test nor the peer opens a provider credential or runs a model.
#[cfg(target_os = "linux")]
#[path = "inspect/linux.rs"]
mod linux;

use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use futures_util::{StreamExt, stream::FuturesUnordered};
use reqwest::{Client, StatusCode};
use rustix::process::{self, Pid, Signal};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(15);

// Native launchers deliberately reject shell interpreters. Build a small
// std-only executable instead of weakening the sandbox for tests.
fn peer(root: &Path) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/inspect/peer.rs");
    let executable = root.join("cli");
    assert!(
        std::process::Command::new("rustc")
            .arg("--edition=2024")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .status()
            .unwrap()
            .success()
    );
    fs::set_permissions(&executable, Permissions::from_mode(0o700)).unwrap();
    executable
}

struct Server {
    child: Child,
    client: Client,
    url: String,
    owner: String,
    _temp: TempDir,
}

impl Server {
    async fn boot(codex: &Path, claude: &Path, opencode: Option<&Path>, network: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let login = home.join(".codex");
        fs::create_dir_all(&login).unwrap();
        for dir in [&home, &login] {
            fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
        }
        // The native launcher may require a private file to mount. No key.
        let placeholder = login.join("auth.json");
        fs::write(&placeholder, b"{}").unwrap();
        fs::set_permissions(placeholder, Permissions::from_mode(0o600)).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lil-code"));
        cmd.env_clear()
            .env("HOME", &home)
            .env("TMPDIR", temp.path())
            .env("SHOULD_NOT_INHERIT", "test")
            .args(["serve", "--profile"])
            .arg(temp.path().join("profile"))
            .args(["--passphrase-stdin", "--print-token", "--codex"])
            .arg(codex)
            .arg("--claude")
            .arg(claude)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        if let Some(path) = opencode {
            cmd.arg("--opencode").arg(path);
        }
        if network {
            cmd.arg("--provider-network");
        }
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"synthetic inspection passphrase\n")
            .await
            .unwrap();
        let mut line = String::new();
        timeout(
            LIMIT,
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut line),
        )
        .await
        .unwrap()
        .unwrap();
        let info: Value = serde_json::from_str(&line).unwrap();
        let url = info["url"].as_str().unwrap().to_owned();
        assert!(url.starts_with("http://127.0.0.1:"));
        Self {
            child,
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(LIMIT)
                .build()
                .unwrap(),
            url,
            owner: info["token"].as_str().unwrap().to_owned(),
            _temp: temp,
        }
    }

    async fn fetch(&self, token: &str, method: &str, body: Value) -> (StatusCode, Value) {
        let response = self
            .client
            .post(format!("{}/v1/{method}", self.url))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let code = response.status();
        let text = response.text().await.unwrap();
        assert!(!text.contains("forbidden-marker"));
        (code, serde_json::from_str(&text).unwrap())
    }

    async fn request(&self, token: &str, method: &str, body: Value, status: StatusCode) -> Value {
        let (code, result) = self.fetch(token, method, body).await;
        assert_eq!(code, status, "{method} returned {result}");
        result
    }

    async fn call(&self, method: &str, body: Value) -> Value {
        self.request(&self.owner, method, body, StatusCode::OK)
            .await
    }
}

fn sandbox_available() -> bool {
    if cfg!(target_os = "macos") {
        Path::new("/usr/bin/sandbox-exec").is_file()
    } else {
        cfg!(target_os = "linux")
            && ["/usr/bin/bwrap", "/bin/bwrap"]
                .iter()
                .any(|p| Path::new(p).is_file())
    }
}

#[tokio::test]
async fn inspection_is_owner_only_and_requires_an_explicit_binding() {
    let temp = tempfile::tempdir().unwrap();
    let cli = peer(temp.path());
    let server = Server::boot(&cli, &cli, None, true).await;
    let desc = server
        .call("api.describe", json!({"method":"agent.inspect"}))
        .await;
    assert_eq!(desc["method"]["grant"], "admin");
    assert_eq!(desc["method"]["mutation"], false);
    let grant = server
        .call(
            "client.issue",
            json!({"requestId":"issue","scopes":["read","run"]}),
        )
        .await;
    server
        .request(
            grant["token"].as_str().unwrap(),
            "agent.inspect",
            json!({"agent":"fake"}),
            StatusCode::FORBIDDEN,
        )
        .await;
    server
        .request(
            &server.owner,
            "agent.inspect",
            json!({"agent":"unknown"}),
            StatusCode::BAD_REQUEST,
        )
        .await;
    server
        .request(
            &server.owner,
            "agent.inspect",
            json!({"agent":"codex","prompt":"no"}),
            StatusCode::BAD_REQUEST,
        )
        .await;
    assert_eq!(
        server.call("agent.inspect", json!({"agent":"fake"})).await["ready"],
        true
    );
    assert_eq!(
        server
            .call("agent.inspect", json!({"agent":"opencode"}))
            .await["status"],
        "notConfigured"
    );
    if !sandbox_available() {
        eprintln!("No process sandbox. Skipping CLI checks.");
        return;
    }
    for agent in ["codex", "claude"] {
        let general = server.call("agent.inspect", json!({"agent":agent})).await;
        if agent == "claude" && !cfg!(any(target_os = "macos", target_os = "linux")) {
            assert_eq!(general["status"], "unsupportedPlatform");
            assert_eq!(general["available"], false);
            continue;
        }
        assert_eq!(general["status"], "accountRequired", "{general}");
        assert_eq!(general["available"], true);
        assert_eq!(general["ready"], false);
        assert_eq!(general["limits"], json!([]));
        let account = server
            .call(
                "account.save",
                json!({"requestId":format!("new-{agent}"),"agent":agent,"name":"Fixture"}),
            )
            .await;
        let id = &account["accountId"];
        let body = json!({"agent":agent,"accountId":id});
        assert_eq!(
            server.call("agent.inspect", body.clone()).await["status"],
            "reauthenticationRequired"
        );
        let mismatch = server
            .request(
                &server.owner,
                "agent.inspect",
                json!({"agent":"opencode","accountId":id}),
                StatusCode::CONFLICT,
            )
            .await;
        assert_eq!(mismatch["error"]["code"], "account_mismatch");
        server
            .call(
                "account.bind",
                json!({"requestId":format!("connect-{agent}"),"accountId":id,"connected":true}),
            )
            .await;
        let check = server.call("agent.inspect", body.clone()).await;
        assert_eq!(check["limits"], json!([]));
        assert!(check.get("usage").is_none());
        let inspected = server
            .call(
                "agent.inspect",
                json!({
                    "agent":agent,"accountId":id,"includeUsage":true
                }),
            )
            .await;
        for field in ["ready", "status", "models", "available"] {
            assert_eq!(check[field], inspected[field], "{field}");
        }
        // A synthetic binary gets metadata, never a real user's login.
        if agent == "claude" {
            #[cfg(target_os = "macos")]
            assert_eq!(inspected["status"], "invalidExecutable", "{inspected}");
            #[cfg(target_os = "linux")]
            assert_eq!(
                inspected["status"], "reauthenticationRequired",
                "{inspected}"
            );
            assert_eq!(inspected["ready"], false);
        } else {
            assert_eq!(inspected["status"], "ready", "{inspected}");
            assert_eq!(inspected["ready"], true);
        }
        assert_eq!(inspected["available"], true);
        if agent == "codex" {
            assert_eq!(inspected["version"], "0.123.4");
            assert_eq!(
                inspected["models"],
                json!([
                    {"id":"gpt-5","inputModalities":["text","image"],"default":true,"reasoningEfforts":["low","high"],"defaultReasoningEffort":"high"},
                    {"id":"o3","inputModalities":["text"],"default":false,"reasoningEfforts":[]}
                ])
            );
            assert_eq!(
                inspected["limits"],
                json!([
                    {"window":"primary","usedPercent":12.5,"windowDurationMins":300,"resetsAt":2000000000},
                    {"window":"secondary","usedPercent":25.0}
                ])
            );
            assert_eq!(
                inspected["usage"],
                json!({"lifetimeTokens":123,"peakDailyTokens":98})
            );
        } else {
            assert_eq!(inspected["version"], "2.1.88");
            assert_eq!(
                inspected["cliReasoningEfforts"],
                json!(["low", "medium", "high"])
            );
            assert_eq!(
                inspected["models"],
                json!([{"id":"sonnet","reasoningEfforts":[]},{"id":"opus","reasoningEfforts":[]}])
            );
            assert!(inspected.get("usage").is_none());
            assert_eq!(inspected["limits"], json!([]));
        }
        if agent == "codex" {
            fs::remove_file(server._temp.path().join("home/.codex/auth.json")).unwrap();
            let expired = server.call("agent.inspect", body.clone()).await;
            assert_eq!(expired["status"], "reauthenticationRequired");
            assert_eq!(expired["ready"], false);
        }
        server
            .call(
                "account.bind",
                json!({"requestId":format!("disconnect-{agent}"),"accountId":id,"connected":false}),
            )
            .await;
        assert_eq!(
            server.call("agent.inspect", body).await["status"],
            "reauthenticationRequired"
        );
    }
    let key = server
        .call(
            "account.save",
            json!({"requestId":"key","name":"Key","agent":"codex","credential":"forbidden-marker"}),
        )
        .await;
    let checked = server
        .call(
            "agent.inspect",
            json!({"agent":"codex","accountId":key["accountId"]}),
        )
        .await;
    assert_eq!(checked["status"], "keyConfigured");
    assert_eq!(checked["ready"], false);
    assert_eq!(checked["models"], json!([]));
}

#[tokio::test]
async fn native_probe_rejects_callbacks_and_oversized_frames_but_tolerates_missing_usage() {
    if !sandbox_available() {
        eprintln!("No process sandbox. Skipping CLI checks.");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let cli = peer(temp.path());
    for (name, status) in [
        ("cli-callback", "probeFailed"),
        ("cli-oversized", "probeFailed"),
        ("cli-optional", "ready"),
    ] {
        let path = temp.path().join(name);
        fs::copy(&cli, &path).unwrap();
        let server = Server::boot(&path, &cli, None, true).await;
        let account = server
            .call(
                "account.save",
                json!({
                    "requestId":"new","agent":"codex","name":"Fixture"
                }),
            )
            .await;
        let id = &account["accountId"];
        server
            .call(
                "account.bind",
                json!({
                    "requestId":"bind","accountId":id,"connected":true
                }),
            )
            .await;
        let result = server
            .call(
                "agent.inspect",
                json!({
                    "agent":"codex","accountId":id,"includeUsage":true
                }),
            )
            .await;
        assert_eq!(result["status"], status, "{name}: {result}");
        assert_eq!(result["ready"], status == "ready");
        assert_eq!(
            result["models"].as_array().unwrap().is_empty(),
            status != "ready"
        );
        assert_eq!(result["limits"], json!([]));
        assert!(result.get("usage").is_none());
        // No native login reference should outlive a successful or failed probe.
        let workers = server._temp.path().join("profile/native-workers");
        assert!(fs::read_dir(workers).unwrap().next().is_none());
    }
}

#[tokio::test]
async fn opencode_v1_is_incompatible_even_with_a_configured_key() {
    if !sandbox_available() {
        eprintln!("No process sandbox. Skipping CLI checks.");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let cli = peer(temp.path());
    for (name, version, status, available) in [
        ("cli-v1", "1.19.6", "invalidExecutable", false),
        ("cli-v2", "2.6.1", "keyConfigured", true),
    ] {
        let path = temp.path().join(name);
        fs::copy(&cli, &path).unwrap();
        let server = Server::boot(&cli, &cli, Some(&path), true).await;
        // A configured path appears before setup. Version checks and local
        // sign-in diagnostics belong to the owner, never the sidebar.
        let grant = server
            .call(
                "client.issue",
                json!({"requestId":"list","scopes":["read"]}),
            )
            .await;
        let reader = grant["token"].as_str().unwrap();
        let list = server
            .request(reader, "agent.list", json!({}), StatusCode::OK)
            .await;
        let entry = list["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["agent"] == "opencode")
            .unwrap();
        assert_eq!(
            *entry,
            json!({"agent":"opencode","available":true,"requiresAccount":true})
        );
        server
            .request(
                reader,
                "agent.inspect",
                json!({"agent":"opencode"}),
                StatusCode::FORBIDDEN,
            )
            .await;
        let before = server
            .call("agent.inspect", json!({"agent":"opencode"}))
            .await;
        assert_eq!(before["version"], version);
        assert_eq!(
            before["status"],
            if available {
                "accountRequired"
            } else {
                "invalidExecutable"
            }
        );
        assert_eq!(before["ready"], false);
        let key = server
            .call(
                "account.save",
                json!({"requestId":"key","name":"Sample","agent":"opencode","credential":"forbidden-marker"}),
            )
            .await;
        let result = server
            .call(
                "agent.inspect",
                json!({"agent":"opencode","accountId":key["accountId"]}),
            )
            .await;
        assert_eq!(result["version"], version);
        assert_eq!(result["status"], status);
        assert_eq!(result["available"], available);
        assert_eq!(result["ready"], false);
        assert_eq!(result["models"], json!([]));
        assert_eq!(
            server
                .request(reader, "agent.list", json!({}), StatusCode::OK)
                .await,
            list
        );
    }
}

#[tokio::test]
async fn hung_or_noisy_programs_are_bounded_and_do_not_lock_sqlite() {
    if !sandbox_available() {
        eprintln!("No process sandbox. Skipping CLI checks.");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let cli = peer(temp.path());
    let huge = temp.path().join("cli-huge");
    let slow = temp.path().join("cli-slow");
    fs::copy(&cli, &huge).unwrap();
    fs::copy(&cli, &slow).unwrap();
    let mut server = Server::boot(&slow, &huge, None, false).await;
    let hung = server.call("agent.inspect", json!({"agent":"codex"})).await;
    assert_eq!(hung["status"], "timedOut");
    let noisy = server
        .call("agent.inspect", json!({"agent":"claude"}))
        .await;
    assert_eq!(noisy["status"], "probeFailed");

    // Four slow probes hold all process slots. The first response is the
    // overflow rejection, so concurrent reads do not rely on a fixed sleep.
    let mut probes: FuturesUnordered<_> = (0..5)
        .map(|_| server.fetch(&server.owner, "agent.inspect", json!({"agent":"codex"})))
        .collect();
    let (code, busy) = probes.next().await.unwrap();
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(busy["error"]["code"], "busy");
    timeout(Duration::from_secs(1), async {
        let response = server.call("account.list", json!({})).await;
        assert_eq!(response["accounts"], json!([]));
        for (agent, status) in [("fake", "ready"), ("opencode", "notConfigured")] {
            let response = server.call("agent.inspect", json!({"agent":agent})).await;
            assert_eq!(response["status"], status);
        }
    })
    .await
    .unwrap();
    // Terminate only this test's server, with all four inspections in flight.
    let pid = Pid::from_raw(server.child.id().unwrap() as i32).unwrap();
    process::kill_process(pid, Signal::TERM).unwrap();
    while let Some((code, cancelled)) = probes.next().await {
        assert_eq!(code, StatusCode::CONFLICT);
        assert_eq!(cancelled["error"]["code"], "stopping");
    }
    drop(probes);
    let exit = timeout(LIMIT, server.child.wait()).await.unwrap().unwrap();
    assert!(exit.success());

    let offline = Server::boot(&cli, &temp.path().join("missing"), None, false).await;
    assert_eq!(
        offline
            .call("agent.inspect", json!({"agent":"claude"}))
            .await["status"],
        "invalidExecutable"
    );
    let key = offline.call("account.save",json!({"requestId":"offline","name":"Key","agent":"codex","credential":"forbidden-marker"})).await;
    let checked = offline
        .call(
            "agent.inspect",
            json!({"agent":"codex","accountId":key["accountId"]}),
        )
        .await;
    assert_eq!(checked["status"], "networkDisabled");
    assert_eq!(checked["ready"], false);
}
