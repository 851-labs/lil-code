//! Owner diagnostics over real HTTP with a disposable, network-free peer.
//! Neither the test nor the peer opens a provider credential or runs a model.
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
const PEER: &str = r###"
use std::{env, io, time::Duration};
fn main() {
    assert!(env::var_os("OPENAI_API_KEY").is_none());
    assert!(env::var_os("ANTHROPIC_API_KEY").is_none());
    assert!(env::var_os("SHOULD_NOT_INHERIT").is_none());
    eprintln!("forbidden-marker");
    let args: Vec<_> = env::args().skip(1).collect();
    let mode = env::args().next().unwrap();
    if args.ends_with(&["--version".into()]) {
        if mode.ends_with("-slow") { std::thread::sleep(Duration::from_secs(30)); }
        if mode.ends_with("-huge") { print!("{}", "x".repeat(150_000)); }
        if mode.ends_with("-v1") { println!("1.19.6"); return; }
        if mode.ends_with("-v2") { println!("opencode 2.6.1"); return; }
        if args.len() > 1 {
            assert_eq!(args, ["--restricted", "--strict-mcp-config", "--version"]);
            println!("2.1.88 (Claude Code) forbidden-marker");
        } else { println!("codex-cli 0.123.4 forbidden-marker"); }
        return;
    }
    if args.ends_with(&["--help".into()]) {
        assert_eq!(args, ["--restricted", "--strict-mcp-config", "--help"]);
        println!("  --effort <level> Choices: low, medium,\n                   high, forbidden-marker");
        println!("  --model <model> alias 'opus' or 'sonnet' or claude-haiku-4.5 or forbidden-marker");
        return;
    }
    if args.ends_with(&["auth".into(),"status".into(),"--json".into()]) {
        assert_eq!(args, ["--restricted", "--strict-mcp-config", "auth", "status", "--json"]);
        println!("{}",r#"{"loggedIn":true,"authMethod":"claude.ai","email":"forbidden-marker@example.com","orgName":"forbidden-marker"}"#);
        return;
    }
    assert!(args.iter().any(|s| s=="app-server"));
    let mut id = 0;
    for line in io::stdin().lines() {
        let line = line.unwrap();
        if line.contains(r#""method":"initialized""#) { continue; }
        id += 1;
        assert!(line.contains(&format!("\"id\":{}",id)));
        let method = |name: &str| line.contains(&format!("\"method\":\"{}\"",name));
        if mode.ends_with("-optional") && (method("account/rateLimits/read") || method("account/usage/read")) {
            println!("{{\"id\":{},\"error\":{{\"code\":-32601,\"message\":\"forbidden-marker\"}}}}",id);
            continue;
        }
        let result = if method("initialize") {
            r#"{}"#
        } else if method("config/read") {
            r#"{"config":{"cli_auth_credentials_store":"file","sandbox_mode":"read-only","approval_policy":"never","web_search":"disabled","model_provider":"openai","features":{"hooks":false,"shell_tool":false,"unified_exec":false,"view_image":false,"apps":false,"plugins":false,"multi_agent":false,"code_mode":false,"js_repl":false,"memories":false,"image_generation":false,"browser_use":false,"computer_use":false}}}"#
        } else if method("account/read") {
            assert!(line.contains(r#""refreshToken":false"#));
            println!("{}",r#"{"method":"account/updated","params":{"email":"forbidden-marker"}}"#);
            r#"{"account":{"type":"chatgpt","email":"forbidden-marker@example.com"},"requiresOpenaiAuth":true}"#
        } else if method("model/list") {
            if mode.ends_with("-callback") {
                println!("{}",r#"{"id":42,"method":"forbidden-marker","params":{}}"#);
            }
            if mode.ends_with("-oversized") {
                println!("{{\"method\":\"notice\",\"params\":\"{}\"}}", "x".repeat(2 * 1024 * 1024));
            }
            assert!(line.contains(r#""includeHidden":false"#));
            assert!(line.contains(r#""modelProvider":"openai""#));
            if line.contains(r#""cursor":"second""#) {
                r#"{"data":[{"model":"o3","isDefault":false,"hidden":false,"inputModalities":["text"]},{"model":"gpt-ignored","hidden":true,"inputModalities":["text"]},{"model":"gpt-image-only","hidden":false,"inputModalities":["image"]},{"id":"gpt-id-only","hidden":false,"inputModalities":["text"]}]}"#
            } else {
                r#"{"data":[{"model":"gpt-5","hidden":false,"inputModalities":["image","text","unknown"],"id":"forbidden-marker","displayName":"forbidden-marker","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high","description":"forbidden-marker"},{"reasoningEffort":"forbidden-marker"}],"defaultReasoningEffort":"high"},{"model":"forbidden-marker@example.com"}],"nextCursor":"second"}"#
            }
        } else if method("account/rateLimits/read") {
            assert!(!line.contains("params"));
            r#"{"rateLimits":{"primary":{"usedPercent":12.5,"windowDurationMins":300,"resetsAt":2000000000},"secondary":{"usedPercent":25},"credits":{"balance":"forbidden-marker"}}}"#
        } else if method("account/usage/read") {
            assert!(!line.contains("params"));
            r#"{"summary":{"lifetimeTokens":123,"peakDailyTokens":98,"untrusted":"forbidden-marker"}}"#
        } else {
            panic!("unexpected method");
        };
        println!("{{\"id\":{},\"result\":{}}}",id,result);
    }
}
"###;

fn peer(root: &Path) -> PathBuf {
    let source = root.join("inspect_peer.rs");
    let executable = root.join("cli");
    fs::write(&source, PEER).unwrap();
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
        if agent == "claude" && !cfg!(target_os = "macos") {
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
        let inspected = server.call("agent.inspect", body.clone()).await;
        // An unsigned fixture can publish metadata but cannot use Keychain.
        if agent == "claude" {
            assert_eq!(inspected["status"], "invalidExecutable", "{inspected}");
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
                    "agent":"codex","accountId":id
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
