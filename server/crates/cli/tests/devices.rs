//! Real local HTTP servers, separate encrypted profiles and only loopback peers.
//! No API token, provider installation or Git configuration from the test host.
#[path = "devices/sidebar.rs"]
mod sidebar;

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use reqwest::{Client, StatusCode, Url, redirect::Policy};
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::{Instant, sleep, timeout},
};

const LIMIT: Duration = Duration::from_secs(25);
const SAMPLE: &str = "sample-never-valid-at-a-provider";

// Decode the actual SVG path supplied to native clients. This parser only
// understands the axis-aligned rectangles emitted by our QR renderer.
fn scan(svg: &str) -> String {
    let size: usize = svg
        .split_once("width=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!((360..=1024).contains(&size));
    let mut black = vec![false; size * size];
    let d = svg
        .split_once(" d=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    for rect in d.split('M').skip(1) {
        let mut numbers = rect
            .split([' ', 'h', 'v', 'H', 'V'])
            .map(|s| s.parse::<usize>().unwrap());
        let (x, y, w, h) = (
            numbers.next().unwrap(),
            numbers.next().unwrap(),
            numbers.next().unwrap(),
            numbers.next().unwrap(),
        );
        for row in y..y + h {
            black[row * size + x..row * size + x + w].fill(true);
        }
    }
    let mut image =
        rqrr::PreparedImage::prepare_from_bitmap(size, size, |x, y| black[y * size + x]);
    let grids = image.detect_grids();
    assert_eq!(grids.len(), 1);
    grids[0].decode().expect("readable QR code").1
}

struct Device {
    child: Child,
    client: Client,
    base: String,
    token: String,
    id: String,
}

impl Device {
    async fn start(root: &Path, name: &str) -> Self {
        Self::configured(root, name, &[]).await
    }

    async fn configured(root: &Path, name: &str, options: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lil-code"))
            .env_clear()
            .env("HOME", root)
            .args(["serve", "--profile"])
            .arg(root.join(name))
            .args(["--port", "0", "--passphrase-stdin", "--print-token"])
            .args(options)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("synthetic profile {name}\n").as_bytes())
            .await
            .unwrap();
        let mut line = String::new();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        timeout(LIMIT, reader.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let ready: Value = serde_json::from_str(&line).expect("server startup response");
        let base = ready["url"].as_str().unwrap().to_owned();
        assert_eq!(Url::parse(&base).unwrap().host_str(), Some("127.0.0.1"));
        let mut device = Self {
            child,
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(LIMIT)
                .build()
                .unwrap(),
            base,
            token: ready["token"].as_str().unwrap().to_owned(),
            id: String::new(),
        };
        device.id = device.ok("server.hello", json!({})).await["deviceId"]
            .as_str()
            .unwrap()
            .to_owned();
        let info = device.ok("device.list", json!({})).await;
        assert_eq!(info["deviceId"], device.id);
        for d in info["devices"].as_array().unwrap() {
            let addr: SocketAddr = d["address"].as_str().unwrap().parse().unwrap();
            assert!(addr.ip().is_loopback());
            assert_ne!(addr.port(), 0);
        }
        device
    }

    async fn stop(mut self) {
        timeout(LIMIT, self.child.kill()).await.unwrap().unwrap();
    }

    async fn request(&self, token: &str, method: &str, params: &Value) -> (StatusCode, Value) {
        let response = self
            .client
            .post(format!("{}/v1/{method}", self.base))
            .bearer_auth(token)
            .json(params)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        assert!(
            !body.to_string().contains(SAMPLE),
            "portable credential appeared in {method}"
        );
        (status, body)
    }

    async fn ok(&self, method: &str, params: Value) -> Value {
        let (status, value) = self.request(&self.token, method, &params).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{method} failed with {:?}",
            value["error"]["code"]
        );
        value
    }

    // Until a page of records arrives a thread or saved patch might be missing.
    async fn until(&self, method: &str, params: Value, ready: impl Fn(&Value) -> bool) -> Value {
        timeout(LIMIT, async {
            loop {
                let (status, result) = self.request(&self.token, method, &params).await;
                assert!(
                    matches!(status, StatusCode::OK | StatusCode::NOT_FOUND),
                    "{method} returned {status}"
                );
                if status == StatusCode::OK && ready(&result) {
                    return result;
                }
                sleep(Duration::from_millis(75)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {method} on {}", self.id))
    }

    async fn set(&self, key: &str, value: &str) {
        self.ok(
            "preferences.set",
            json!({"requestId":format!("set-{key}"),"key":key,"value":value}),
        )
        .await;
    }

    async fn invite(&self, id: &str) -> Value {
        let params = json!({"requestId":id});
        let invite = self.ok("device.invite", params.clone()).await;
        assert!(invite["code"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(
            invite["qrSvg"]
                .as_str()
                .is_some_and(|s| s.contains("<svg") && s.contains("</svg>"))
        );
        let expires = Duration::from_millis(invite["expiresAt"].as_u64().unwrap());
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        assert!(expires > now && expires <= now + Duration::from_secs(300));
        // Avoid printing the code in failed assertion output.
        assert!(invite == self.ok("device.invite", params).await);
        let scanned = scan(invite["qrSvg"].as_str().unwrap());
        assert!(invite["code"] == scanned);
        json!(scanned)
    }

    async fn join(&self, code: &Value) {
        let params = json!({"requestId":"join","code":code});
        for _ in 0..2 {
            assert_eq!(self.ok("device.join", params.clone()).await["ok"], true);
        }
    }

    async fn account(&self, name: &str) -> Value {
        let profile = self
            .ok(
                "account.save",
                json!({
                    "requestId": format!("save-{name}"),
                    "name": name, "agent": "codex", "credential": SAMPLE
                }),
            )
            .await;
        assert_eq!(profile["credentialStatus"], "apiKey");
        assert!(profile.get("credential").is_none());
        profile
    }

    async fn received(&self, profile: &Value) {
        self.until("account.list", json!({}), |v| {
            v["accounts"].as_array().unwrap().contains(profile)
        })
        .await;
    }
}

#[tokio::test]
async fn pairing_requires_a_valid_invitation_and_revocation_stops_both_directions() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let a = Device::start(root, "founder").await;
    let b = Device::start(root, "second").await;
    assert_ne!(a.id, b.id);
    let token = a
        .ok(
            "client.issue",
            json!({"requestId":"token","scopes":["read","run","approve"]}),
        )
        .await;
    let ordinary = token["token"].as_str().unwrap();
    assert_eq!(
        a.request(ordinary, "device.invite", &json!({"requestId":"denied"}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let code = a.invite("first").await;
    // Corrupt the secret but keep its length and the actual founder address,
    // so the founder has to authenticate the request over the peer link.
    let mut wrong = code.as_str().unwrap().to_string();
    let last = wrong.pop().unwrap();
    wrong.push(if last == 'A' { 'Q' } else { 'A' });
    let (status, denied) = b
        .request(
            &b.token,
            "device.join",
            &json!({"requestId":"wrong","code":wrong}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(denied["error"]["code"], "pairing_failed");
    assert_eq!(b.ok("device.list", json!({})).await["founderId"], b.id);
    b.join(&code).await;
    assert_eq!(b.ok("device.list", json!({})).await["founderId"], a.id);
    // Full membership does not grant group administration or replicate API client tokens.
    assert_eq!(
        b.request(&b.token, "device.invite", &json!({"requestId":"denied"}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        b.request(
            &b.token,
            "device.revoke",
            &json!({"requestId":"deny-remove","deviceId":b.id}),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        b.request(ordinary, "project.list", &json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
    let original = a.account("Before").await;
    b.received(&original).await;
    b.set("theme", "dark").await;
    a.until("preferences.read", json!({}), |v| v["theme"] == "dark")
        .await;
    let founder = a.id.clone();
    let other = b.id.clone();
    let remove = json!({"requestId":"revoke","deviceId":other});
    assert_eq!(a.ok("device.revoke", remove).await["ok"], true);
    a.stop().await;
    let a = Device::start(root, "founder").await;
    assert_eq!(a.id, founder);
    let list = a.ok("device.list", json!({})).await;
    assert!(list["revoked"].as_array().unwrap().contains(&json!(other)));
    assert!(
        list["devices"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["deviceId"] != other)
    );
    let later = a.account("After").await;
    b.set("defaultModel", "sample-after-removal").await;
    // Both processes stay up for several peer exchange intervals. Observe
    // the entire window so a transient leak cannot count as a passing test.
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let accounts = b.ok("account.list", json!({})).await;
        assert!(
            accounts["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|account| account["accountId"] != later["accountId"])
        );
        assert!(a.ok("preferences.read", json!({})).await["defaultModel"].is_null());
        if Instant::now() >= deadline {
            break;
        }
        sleep(Duration::from_millis(150)).await;
    }
    a.stop().await;
    b.stop().await;
}

async fn saved_turn(a: &Device, b: &Device, root: &Path) -> (Value, Value, Value) {
    let project = root.join("demo");
    fs::create_dir(&project).unwrap();
    let status = Command::new("/usr/bin/git")
        .current_dir(&project)
        .env_clear()
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["init", "--quiet", "--template="])
        .status()
        .await
        .unwrap();
    assert!(status.success());
    fs::write(project.join("before.txt"), "unrelated prior change\n").unwrap();
    let project_id = a
        .ok(
            "project.register",
            json!({"requestId":"project","path":project,"trusted":true}),
        )
        .await["projectId"]
        .clone();
    let start = a
        .ok(
            "thread.start",
            json!({
                "requestId": "start", "agent": "fake", "projectId": project_id,
                "access": "edit", "prompt": "ask"
            }),
        )
        .await;
    let query = json!({"threadId":start["threadId"]});
    let waiting = a
        .until("thread.read", query.clone(), |s| {
            s["thread"]["status"] == "waiting"
        })
        .await;
    // A peer can observe that the owner is waiting. It cannot answer even
    // when supplied with a valid approval ID from the owner.
    let remote = b
        .until("thread.read", query.clone(), |s| {
            s["thread"]["status"] == "waiting"
        })
        .await;
    assert_eq!(remote["pending"], json!([]));
    assert!(waiting["thread"]["path"].is_string());
    assert!(remote["thread"]["path"].is_null());
    let decision = json!({
        "requestId":"yes", "threadId":start["threadId"], "turnId":start["turnId"],
        "approvalId":waiting["pending"][0]["approvalId"], "decision":"allowOnce"
    });
    let (status, denied) = b.request(&b.token, "approval.respond", &decision).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(denied["error"]["code"], "wrong_owner");
    // Simulate a change while this turn is active. A pre-existing file
    // that remained untouched must not appear in the transmitted review.
    fs::write(project.join("sample.txt"), "unsaved fixture change\n").unwrap();
    a.ok("approval.respond", decision).await;
    a.ok(
        "thread.update",
        json!({"requestId":"pin","threadId":start["threadId"],"pinned":true}),
    )
    .await;
    let snapshot = a
        .until("thread.read", query.clone(), |s| {
            s["thread"]["status"] == "completed"
        })
        .await;
    assert!(
        snapshot["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["role"] == "tool")
    );
    let patch = a.ok("changes.diff", query.clone()).await;
    assert!(!patch.to_string().contains("unrelated prior change"));
    assert_eq!(patch["files"].as_array().unwrap().len(), 1);
    assert!(
        patch["files"][0]["patch"]
            .as_str()
            .unwrap()
            .contains("unsaved fixture change")
    );
    (query, snapshot, patch)
}

#[tokio::test]
async fn durable_intermediate_forwards_accounts_history_and_offline_changes() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let a = Device::start(root, "laptop").await;
    let b = Device::start(root, "mini").await;
    let c = Device::start(root, "phone").await;
    let first = a.account("Initial").await;
    let invitation = a.invite("mini").await;
    b.join(&invitation).await;
    b.received(&first).await;
    let replay = json!({"requestId":"replay","code":invitation});
    let (status, denied) = c.request(&c.token, "device.join", &replay).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(denied["error"]["code"], "pairing_failed");
    c.join(&a.invite("phone").await).await;
    c.received(&first).await;
    b.until("device.list", json!({}), |v| {
        v["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["deviceId"] == c.id && d["lastSync"].is_u64())
    })
    .await;
    let (aid, bid, cid) = (a.id.clone(), b.id.clone(), c.id.clone());

    // After setup the laptop and phone are never running at the same time.
    c.stop().await;
    let later = a.account("Future").await;
    a.set("theme", "dark").await;
    a.set("defaultModel", "offline-laptop").await;
    a.set("defaultAccountId", later["accountId"].as_str().unwrap())
        .await;
    a.set("shortcut.newThread", "cmd+n").await;
    let (query, snapshot, patch) = saved_turn(&a, &b, root).await;
    b.received(&later).await;
    b.until("preferences.read", json!({}), |v| {
        v["shortcuts"]["newThread"] == "cmd+n"
    })
    .await;
    b.until("thread.read", query.clone(), |v| {
        v["thread"]["pinned"] == true && v["items"] == snapshot["items"]
    })
    .await;
    b.until("changes.diff", query.clone(), |v| v == &patch)
        .await;
    a.stop().await;
    b.stop().await;
    fs::rename(root.join("demo"), root.join("old-demo")).unwrap();

    // The phone has its own independent edit before the relay comes back.
    let c = Device::start(root, "phone").await;
    assert_eq!(c.id, cid);
    c.set("shortcut.stop", "esc").await;
    c.set("defaultAgent", "codex").await;
    c.set("defaultModel", "offline-phone").await;
    let b = Device::start(root, "mini").await;
    assert_eq!(b.id, bid);
    c.received(&later).await;
    let prefs = c
        .until("preferences.read", json!({}), |v| {
            v["theme"] == "dark"
                && v["shortcuts"]["newThread"] == "cmd+n"
                && v["defaultAccountId"] == later["accountId"]
        })
        .await;
    assert_eq!(prefs["shortcuts"]["stop"], "esc");
    assert_eq!(prefs["defaultAgent"], "codex");
    // Both devices set the same key offline. Regardless of which wins,
    // all three must converge and keep the independent shortcut changes.
    assert!(matches!(
        prefs["defaultModel"].as_str(),
        Some("offline-laptop" | "offline-phone")
    ));
    b.until("preferences.read", json!({}), |v| v == &prefs)
        .await;
    let received = c
        .until("thread.read", query.clone(), |v| {
            v["thread"]["pinned"] == true
                && v["items"] == snapshot["items"]
                && v["turns"] == snapshot["turns"]
        })
        .await;
    assert_eq!(received["thread"]["ownerId"], aid);
    assert!(received["thread"]["path"].is_null());
    assert_eq!(received["pending"], json!([]));
    let project = c.ok("project.list", json!({})).await["projects"][0].clone();
    assert_eq!(project["projectId"], snapshot["thread"]["projectId"]);
    assert_eq!(project["trusted"], false);
    assert!(project["path"].is_null());
    c.until("changes.diff", query.clone(), |v| v == &patch)
        .await;
    let (status, denied) = c
        .request(
            &c.token,
            "turn.start",
            &json!({"requestId":"remote","threadId":query["threadId"],"prompt":"rejected"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(denied["error"]["code"], "wrong_owner");
    let cleared = c
        .ok(
            "account.save",
            json!({
                "requestId":"clear", "accountId": first["accountId"],
                "agent":"codex", "name":"Renamed", "clearCredential":true
            }),
        )
        .await;
    assert_eq!(cleared["credentialStatus"], "reauthenticationRequired");
    b.received(&cleared).await;
    c.stop().await;

    let a = Device::start(root, "laptop").await;
    assert_eq!(a.id, aid);
    a.until("preferences.read", json!({}), |v| v == &prefs)
        .await;
    a.received(&cleared).await;
    a.ok(
        "device.revoke",
        json!({"requestId":"remove-phone","deviceId":cid}),
    )
    .await;
    b.until("device.list", json!({}), |v| {
        v["revoked"].as_array().unwrap().contains(&json!(cid))
    })
    .await;
    a.stop().await;
    b.stop().await;
}

#[tokio::test]
async fn pair_cli_accepts_private_stdin_and_replaces_an_unused_invite() {
    let temp = tempdir().unwrap();
    let a = Device::start(temp.path(), "host").await;
    let b = Device::start(temp.path(), "guest").await;
    let old = a.invite("superseded").await;
    let cli = |device: &Device| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lil-code"));
        cmd.env_clear()
            .env("LIL_CODE_URL", &device.base)
            .env("LIL_CODE_TOKEN", &device.token)
            .arg("pair")
            .kill_on_drop(true);
        cmd
    };
    let invitation = cli(&a)
        .args(["invite", "--code-only"])
        .output()
        .await
        .unwrap();
    assert!(invitation.status.success() && invitation.stderr.is_empty());
    let (status, denied) = b
        .request(
            &b.token,
            "device.join",
            &json!({"requestId":"superseded","code":old}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(denied["error"]["code"], "pairing_failed");
    let mut guest = cli(&b)
        .args(["join", "--code-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    guest
        .stdin
        .take()
        .unwrap()
        .write_all(&invitation.stdout)
        .await
        .unwrap();
    let joined = timeout(LIMIT, guest.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(joined.status.success() && joined.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&joined.stdout).unwrap(),
        json!({"ok":true})
    );
    assert_eq!(b.ok("device.list", json!({})).await["founderId"], a.id);
    b.stop().await;
    a.stop().await;
}

#[path = "devices/remote.rs"]
mod remote;

#[tokio::test]
async fn shared_profile_keeps_each_machines_native_login_local() {
    let root = tempdir().unwrap();
    let a = Device::start(root.path(), "alpha").await;
    let b = Device::start(root.path(), "beta").await;
    let account = a
        .ok(
            "account.save",
            json!({"requestId":"new","agent":"codex","name":"Personal"}),
        )
        .await;
    let id = &account["accountId"];
    let params = json!({"requestId":"connect","accountId":id,"connected":true});
    let local = a.ok("account.bind", params.clone()).await;
    assert_eq!(local["credentialStatus"], "localLogin");
    assert_eq!(local, a.ok("account.bind", params).await);
    a.stop().await;
    let a = Device::start(root.path(), "alpha").await;
    assert_eq!(a.ok("account.list", json!({})).await["accounts"][0], local);
    b.join(&a.invite("pair").await).await;
    b.received(&account).await;
    assert_eq!(account["credentialStatus"], "reauthenticationRequired");
    assert_eq!(account["auth"], "subscription");
    let (status, refused) = b
        .request(
            &b.token,
            "account.save",
            &json!({"requestId":"rotate","accountId":id,"agent":"codex","name":"Personal","credential":SAMPLE}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["error"]["code"], "account_mismatch");
    let portable = b
        .ok(
            "account.save",
            json!({"requestId":"separate","agent":"codex","name":"Key","auth":"apiKey","credential":SAMPLE}),
        )
        .await;
    assert_eq!(portable["auth"], "apiKey");
    a.received(&portable).await;
    a.received(&local).await;
    assert_eq!(
        a.ok(
            "account.bind",
            json!({"requestId":"disconnect","accountId":id,"connected":false})
        )
        .await,
        account
    );
    a.stop().await;
    b.stop().await;
}
