//! Owner-only API with an isolated gh peer. No credential store, real gh
//! executable, network remote, user configuration or shell command is used.
use reqwest::{Client, redirect::Policy};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command as Git, Stdio},
    time::Duration,
};
use tempfile::{TempDir, tempdir};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

const LIMIT: Duration = Duration::from_secs(25);

const PEER: &str = r#"#!/usr/bin/python3 -I
import json, os, sys, time
from pathlib import Path
root = Path(os.environ["HOME"])
assert root == Path(__file__).parent
assert os.getcwd() == "/"
assert sys.argv[1:] == ["api", "graphql", "--hostname", "github.com", "--method", "POST", "--input", "-"]
for name in ("GH_TOKEN", "GH_DEBUG", "GITHUB_TOKEN", "LIL_CODE_TOKEN", "GH_HOST", "GH_REPO"):
    assert name not in os.environ
assert os.environ["GH_PROMPT_DISABLED"] == "1"
request = json.load(sys.stdin)
q = request["query"]
v = request["variables"]
mode = (root / "mode").read_text()
oid = (root / "head").read_text()
repo = {"nameWithOwner":"Example/Sample", "id":"repo-id"}
pr = {"number":7, "state":"OPEN", "isDraft":True, "title":"Topic", "body":"Summary",
      "baseRefName":"main", "headRefName":"feature/one", "headRefOid":oid,
      "repository":repo.copy(), "headRepository":repo.copy(),
      "unknown":"private-probe-diagnostic"}
with (root / "log").open("a") as log:
    log.write(q.split("(")[0]+"\n")
print("private-probe-diagnostic", file=sys.stderr)

def hold():
    (root / "started").touch()
    for i in range(250):
        if (root / "release").exists():
            return
        time.sleep(.02)
    raise RuntimeError("timeout")
def respond(data):
    print(json.dumps({"data":data}))
    sys.exit(0)

if q.startswith("query"):
    assert v["owner"] == "example" and v["repo"] == "sample"
if q.startswith("query LilCodeList"):
    assert v["head"] == "feature/one"
    repo["pullRequests"] = {"totalCount": 1, "nodes":[pr]}
    respond({"repository":repo})
if q.startswith("query LilCodeRead"):
    assert v["number"] == 7
    if mode == "errors":
        print(json.dumps({"data": {}, "errors":[{"message":"private-probe-diagnostic"}]}))
        sys.exit(0)
    if mode == "huge":
        print("x" * (2 * 1024 * 1024 + 1))
        sys.exit(0)
    if mode == "hold-read":
        hold()
    checks = {"state":"PENDING","contexts":{"totalCount":2,"nodes":[
        {"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"SUCCESS"},
        {"__typename":"StatusContext","context":"check","state":"PENDING"}]}}
    pr["commits"] = {"nodes":[{"commit":{"oid":oid, "statusCheckRollup":None if mode=="empty" else checks}}]}
    pr["reviewThreads"] = {"totalCount":1,"nodes":[{"path":"a.txt","line":3,
        "isResolved":False,"isOutdated":False,
        "comments":{"totalCount":6,"nodes":[{"author":{"login":"reviewer"},"body":"Needs a test."}]}}]}
    pr["reviewDecision"] = "CHANGES_REQUESTED"
    repo["pullRequest"] = pr
    respond({"repository":repo})
if q.startswith("query LilCodeVerify"):
    assert v["head"] == "refs/heads/feature/one" and v["base"] == "refs/heads/main"
    if mode == "hold-verify":
        hold()
    repo["viewerPermission"] = "READ" if mode=="read-only" else "WRITE"
    repo["base"] = {"target":{"oid":"0"*40}}
    repo["head"] = {"target":{"oid":"1"*40 if mode=="stale" else oid}}
    if mode == "renamed":
        repo["nameWithOwner"] = "Else/Where"
    respond({"repository":repo})
assert q.startswith("mutation LilCodeCreate")
if mode == "hold-create":
    hold()
if mode == "ambiguous":
    sys.exit(1)
payload = v["input"]
assert payload["title"] == "Topic" and payload["draft"] == True
assert payload["repositoryId"] == "repo-id" and payload["headRepositoryId"] == "repo-id"
assert payload["headRefName"] == pr["headRefName"] and payload["baseRefName"] == pr["baseRefName"]
assert payload["body"] == "@example\n--help {owner} $(echo test)" and "@example" not in q
if mode == "moved":
    pr["headRefOid"]="2"*40
respond({"createPullRequest":{"clientMutationId":payload["clientMutationId"],"pullRequest":pr}})
"#;

fn git(root: &Path, args: &[&str], input: &str) -> String {
    let mut p = Git::new("/usr/bin/git")
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = p.wait_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

struct Sample {
    _temp: TempDir,
    root: PathBuf,
    repo: PathBuf,
    head: String,
}

impl Sample {
    fn new() -> Self {
        let temp = tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let repo = root.join("sample");
        fs::create_dir(&repo).unwrap();
        git(
            &repo,
            &[
                "init",
                "--quiet",
                "--template=",
                "--initial-branch=feature/one",
            ],
            "",
        );
        git(
            &repo,
            &["fast-import", "--quiet", "--done"],
            concat!(
                "commit refs/heads/feature/one\n",
                "committer Test <test@example.invalid> 1000000000 +0000\n",
                "data 5\nbase\n",
                "M 100644 inline a.txt\ndata 5\nbase\n\ndone\n"
            ),
        );
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:example/sample.git",
            ],
            "",
        );
        let head = git(&repo, &["rev-parse", "HEAD"], "");
        fs::write(root.join("head"), &head).unwrap();
        fs::write(root.join("mode"), "ok").unwrap();
        let bin = root.join("gh-sample");
        fs::write(&bin, PEER).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            _temp: temp,
            root,
            repo,
            head,
        }
    }
    fn mode(&self, mode: &str) {
        fs::write(self.root.join("mode"), mode).unwrap()
    }
    fn log(&self) -> String {
        fs::read_to_string(self.root.join("log")).unwrap_or_default()
    }
    async fn hold(&self) {
        timeout(Duration::from_secs(8), async {
            while !self.root.join("started").exists() {
                sleep(Duration::from_millis(10)).await
            }
        })
        .await
        .unwrap();
    }
    fn release(&self) {
        fs::write(self.root.join("release"), "").unwrap()
    }
    async fn start(&self, network: bool) -> Server {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lil-code"));
        cmd.current_dir(&self.root)
            .env_clear()
            .env("HOME", &self.root)
            .env("LIL_CODE_TOKEN", "do-not-forward")
            .env("GH_TOKEN", "do-not-forward")
            .env("GITHUB_TOKEN", "do-not-forward")
            .env("GH_HOST", "sample.invalid")
            .env("GH_DEBUG", "api")
            .env("GH_REPO", "different/repo")
            .args(["serve", "--profile"])
            .arg(self.root.join("profile"))
            .args(["--passphrase-stdin", "--print-token", "--gh"])
            .arg(self.root.join("gh-sample"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        if network {
            cmd.arg("--provider-network");
        }
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"pull tests isolated profile\n")
            .await
            .unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        timeout(LIMIT, out.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap();
        let url = ready["url"].as_str().unwrap().to_owned();
        assert!(url.starts_with("http://127.0.0.1:"));
        let client = Client::builder()
            .timeout(LIMIT)
            .no_proxy()
            .redirect(Policy::none())
            .build()
            .unwrap();
        let s = Server {
            child,
            client,
            url,
            token: ready["token"].as_str().unwrap().to_owned(),
        };
        s.ok(
            "project.register",
            json!({"requestId":"register","path":self.repo,"trusted":true}),
        )
        .await;
        s
    }
    fn publish(&self, project: &Value) -> Value {
        json!({
            "projectId":project, "repository":"example/sample", "head":"feature/one", "base":"main",
            "title":"Topic", "requestId":"publish-one","expectedHead":self.head,"publish":true,
            "body":"@example\n--help {owner} $(echo test)", "draft":true
        })
    }
}

struct Server {
    child: Child,
    client: Client,
    url: String,
    token: String,
}

impl Server {
    async fn post(&self, token: &str, method: &str, body: Value, status: u16) -> Value {
        let reply = self
            .client
            .post(format!("{}/v1/{method}", self.url))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let code = reply.status().as_u16();
        let raw = reply.text().await.unwrap();
        assert!(!raw.contains("private-probe-diagnostic"));
        assert_eq!(code, status, "{method} {raw}");
        serde_json::from_str(&raw).unwrap()
    }
    async fn ok(&self, method: &str, body: Value) -> Value {
        self.post(&self.token, method, body, 200).await
    }
    async fn failure(&self, method: &str, body: Value, status: u16, code: &str) {
        let v = self.post(&self.token, method, body, status).await;
        assert_eq!(v["error"]["code"], code);
    }
    async fn project(&self) -> Value {
        self.ok("project.list", json!({})).await["projects"][0]["projectId"].clone()
    }
    async fn stop(mut self) {
        self.child.kill().await.unwrap();
    }
}

fn inspect(id: &Value) -> Value {
    json!({"projectId":id,"repository":"example/sample","number":7})
}

#[tokio::test]
async fn inspect_checks_and_inline_reviews_without_blocking_other_api_calls() {
    let sample = Sample::new();
    let server = sample.start(true).await;
    let id = server.project().await;
    let input = inspect(&id);
    let listing = server
        .ok(
            "pull.list",
            json!({"projectId":id,"repository":"example/sample","head":"feature/one"}),
        )
        .await;
    assert_eq!(listing["totalCount"], 1);
    assert_eq!(listing["pulls"][0]["number"], 7);
    assert_eq!(listing["pulls"][0]["headRepository"], "Example/Sample");
    assert_eq!(listing["truncated"], false);
    sample.mode("hold-read");
    let (detail, ()) = tokio::join!(server.ok("pull.read", input.clone()), async {
        sample.hold().await;
        let reply = timeout(Duration::from_secs(2), server.ok("server.hello", json!({})))
            .await
            .unwrap();
        assert_eq!(reply["version"], 1);
        sample.release();
    });
    assert_eq!(detail["pull"]["headOid"], sample.head);
    assert_eq!(
        detail["pull"]["url"],
        "https://github.com/example/sample/pull/7"
    );
    assert_eq!(detail["reviewDecision"], "CHANGES_REQUESTED");
    assert_eq!(detail["reviewCount"], 1);
    assert_eq!(detail["checkCount"], 2);
    assert_eq!(detail["checks"][0]["conclusion"], "SUCCESS");
    assert_eq!(detail["checks"][1]["status"], "PENDING");
    assert_eq!(detail["reviews"][0]["comments"][0]["body"], "Needs a test.");
    assert_eq!(detail["truncated"], true);
    sample.mode("empty");
    let empty = server.ok("pull.read", input.clone()).await;
    assert!(empty["checkState"].is_null());
    assert_eq!(empty["checkCount"], 0);
    for mode in ["errors", "huge"] {
        sample.mode(mode);
        server
            .failure("pull.read", input.clone(), 409, "github_unavailable")
            .await;
    }
    assert_eq!(sample.log().matches("mutation").count(), 0);
    server.stop().await;
}

#[tokio::test]
async fn owner_must_select_a_trusted_repository_and_enable_network() {
    let sample = Sample::new();
    let server = sample.start(false).await;
    let id = server.project().await;
    server
        .failure("pull.read", inspect(&id), 409, "github_disabled")
        .await;
    server.stop().await;

    let server = sample.start(true).await;
    let delegated = server
        .ok(
            "client.issue",
            json!({"requestId":"limited","scopes":["read","run","approve"],"projectId":id}),
        )
        .await;
    for (method, p) in [
        ("pull.read", inspect(&id)),
        ("pull.create", sample.publish(&id)),
    ] {
        server
            .post(delegated["token"].as_str().unwrap(), method, p, 403)
            .await;
    }
    let mut mismatched = inspect(&id);
    mismatched["repository"] = json!("other/sample");
    server
        .failure("pull.read", mismatched, 409, "repository_mismatch")
        .await;
    for (field, value) in [
        ("repository", json!("../../example/sample")),
        ("publish", json!(false)),
        ("head", json!("--help")),
        ("base", json!("a:other")),
        ("base", json!("feature/one")),
        ("unknown", json!("x")),
        ("expectedHead", json!("HEAD")),
    ] {
        let mut publish = sample.publish(&id);
        publish[field] = value;
        server
            .failure("pull.create", publish, 400, "invalid_params")
            .await;
    }
    let mut stale = sample.publish(&id);
    stale["expectedHead"] = json!("0".repeat(40));
    server
        .failure("pull.create", stale, 409, "stale_head")
        .await;
    git(
        &sample.repo,
        &[
            "config",
            "remote.origin.pushurl",
            "https://example.invalid/example/sample",
        ],
        "",
    );
    server
        .failure("pull.read", inspect(&id), 409, "repository_mismatch")
        .await;
    git(
        &sample.repo,
        &["config", "--unset", "remote.origin.pushurl"],
        "",
    );
    git(
        &sample.repo,
        &[
            "config",
            "url.https://example.invalid/.insteadOf",
            "git@github.com:",
        ],
        "",
    );
    server
        .failure("pull.read", inspect(&id), 409, "repository_mismatch")
        .await;
    server
        .ok(
            "project.bind",
            json!({"requestId":"unbind","projectId":id,"path":sample.repo,"trusted":false}),
        )
        .await;
    server
        .failure("pull.read", inspect(&id), 409, "untrusted")
        .await;
    assert_eq!(sample.log(), "");
    server.stop().await;
}

#[tokio::test]
async fn stale_remote_or_rebinding_during_preflight_prevents_publication() {
    let sample = Sample::new();
    let server = sample.start(true).await;
    let id = server.project().await;
    for (mode, status, code) in [
        ("stale", 409, "stale_head"),
        ("read-only", 403, "forbidden"),
        ("renamed", 409, "repository_mismatch"),
    ] {
        sample.mode(mode);
        server
            .failure("pull.create", sample.publish(&id), status, code)
            .await;
    }
    sample.mode("hold-verify");
    tokio::join!(
        server.failure("pull.create", sample.publish(&id), 409, "untrusted"),
        async {
            sample.hold().await;
            server
                .ok(
                    "project.bind",
                    json!({"requestId":"unbind","projectId":id,"path":sample.repo,"trusted":false}),
                )
                .await;
            sample.release();
        }
    );
    assert_eq!(sample.log().matches("mutation").count(), 0);
    server.stop().await;
}

#[tokio::test]
async fn one_explicit_publication_reserves_its_id_before_remote_io_and_replays_after_restart() {
    let sample = Sample::new();
    let server = sample.start(true).await;
    let id = server.project().await;
    let request = sample.publish(&id);
    sample.mode("hold-create");
    let (published, ()) = tokio::join!(server.ok("pull.create", request.clone()), async {
        sample.hold().await;
        server
            .failure("pull.create", request.clone(), 409, "publication_unknown")
            .await;
        let mut changed = request.clone();
        changed["title"] = json!("Other");
        server
            .failure("pull.create", changed, 409, "request_conflict")
            .await;
        sample.release();
    });
    assert_eq!(published["headMatches"], true);
    assert_eq!(published["pull"]["number"], 7);
    assert_eq!(server.ok("pull.create", request.clone()).await, published);
    server.stop().await;
    let server = sample.start(true).await;
    assert_eq!(server.ok("pull.create", request).await, published);
    assert_eq!(
        sample.log(),
        "query LilCodeVerify\nmutation LilCodeCreate\n"
    );
    server.stop().await;
}

#[tokio::test]
async fn unknown_result_never_repeats_and_a_racing_head_is_reported() {
    let sample = Sample::new();
    let server = sample.start(true).await;
    let id = server.project().await;
    let mut request = sample.publish(&id);
    sample.mode("ambiguous");
    server
        .failure("pull.create", request.clone(), 409, "publication_unknown")
        .await;
    server.stop().await;
    let server = sample.start(true).await;
    server
        .failure("pull.create", request.clone(), 409, "publication_unknown")
        .await;
    server
        .failure(
            "project.update",
            json!({"projectId":id,"name":"changed","requestId":"publish-one"}),
            409,
            "request_conflict",
        )
        .await;
    assert_eq!(sample.log().matches("mutation").count(), 1);
    sample.mode("moved");
    request["requestId"] = json!("new-explicit-publication");
    let receipt = server.ok("pull.create", request.clone()).await;
    assert_eq!(receipt["headMatches"], false);
    assert_eq!(receipt["pull"]["headOid"], "2".repeat(40));
    assert_eq!(server.ok("pull.create", request).await, receipt);
    assert_eq!(sample.log().matches("mutation").count(), 2);
    server.stop().await;
}

#[tokio::test]
async fn refuse_a_configured_cli_inside_another_bound_project() {
    let sample = Sample::new();
    let other = sample.root.join("other");
    fs::create_dir(&other).unwrap();
    let program = sample.root.join("gh-sample");
    fs::rename(&program, other.join("tool")).unwrap();
    std::os::unix::fs::symlink(other.join("tool"), &program).unwrap();
    let server = sample.start(true).await;
    let id = server.project().await;
    server
        .ok(
            "project.register",
            json!({"requestId":"other","path":other,"trusted":true}),
        )
        .await;
    server
        .failure("pull.read", inspect(&id), 409, "github_disabled")
        .await;
    assert_eq!(sample.log(), "");
    server.stop().await;
}
