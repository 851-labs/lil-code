//! Real server and PTY, private scratch projects and a synthetic environment.
//! Use only operating-system tools and the deterministic fake agent.
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, Url, redirect::Policy};
use rustix::process::{self, Pid, Signal};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tempfile::tempdir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

const LIMIT: Duration = Duration::from_secs(20);
const SAMPLE: &str = "synthetic-inherited-marker";

fn client() -> Client {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(LIMIT)
        .build()
        .unwrap()
}

struct Server {
    child: Child,
    api: Api,
}

#[derive(Clone)]
struct Api {
    client: Client,
    url: String,
    token: String,
}

impl Server {
    async fn start(dir: &Path) -> Self {
        let startup = dir.join(".profile");
        fs::write(&startup, "echo startup-file-was-read > unexpected\n").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_lil-code"))
            .env_clear()
            .current_dir(dir)
            .env("HOME", dir)
            .env("ENV", &startup)
            .env("BASH_ENV", &startup)
            .env("LIL_CODE_TOKEN", SAMPLE)
            .env("OPENAI_API_KEY", SAMPLE)
            .args(["serve", "--profile"])
            .arg(dir.join("profile"))
            .args(["--port", "0", "--passphrase-stdin", "--print-token"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"private terminal test profile\n")
            .await
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        timeout(LIMIT, stdout.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap();
        let url = ready["url"]
            .as_str()
            .unwrap()
            .trim_end_matches('/')
            .to_owned();
        assert_eq!(Url::parse(&url).unwrap().host_str(), Some("127.0.0.1"));
        let api = Api {
            client: client(),
            url,
            token: ready["token"].as_str().unwrap().into(),
        };
        Self { child, api }
    }

    async fn shutdown(mut self) {
        let pid = Pid::from_raw(self.child.id().unwrap() as i32).unwrap();
        process::kill_process(pid, Signal::TERM).unwrap();
        let status = timeout(LIMIT, self.child.wait()).await.unwrap().unwrap();
        assert!(status.success());
    }
}

impl Api {
    async fn request(&self, method: &str, mut params: Value, status: u16) -> Value {
        if !matches!(
            method,
            "terminal.read"
                | "terminal.list"
                | "file.read"
                | "thread.read"
                | "api.list"
                | "server.hello"
        ) && params.get("requestId").is_none()
        {
            params["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let response = self
            .client
            .post(format!("{}/v1/{method}", self.url))
            .bearer_auth(&self.token)
            .json(&params)
            .send()
            .await
            .unwrap();
        let actual = response.status().as_u16();
        let body: Value = response.json().await.unwrap();
        assert_eq!(actual, status, "{method}: {:?}", body["error"]);
        body
    }

    async fn ok(&self, method: &str, params: Value) -> Value {
        self.request(method, params, 200).await
    }

    async fn register(&self, path: &Path, trusted: bool) -> Value {
        fs::create_dir(path).unwrap();
        self.ok("project.register", json!({"path":path,"trusted":trusted}))
            .await["projectId"]
            .clone()
    }

    async fn open(&self, project: &Value) -> Value {
        self.ok("terminal.open", json!({"projectId":project})).await["terminalId"].clone()
    }

    async fn input(&self, id: &Value, bytes: &[u8]) {
        self.ok(
            "terminal.input",
            json!({"terminalId":id,"dataBase64":STANDARD.encode(bytes)}),
        )
        .await;
    }

    async fn read_until(&self, id: &Value, mut cursor: u64, marker: &[u8]) -> (Vec<u8>, u64) {
        timeout(LIMIT, async {
            let mut out = Vec::new();
            loop {
                let result = self
                    .ok("terminal.read", json!({"terminalId":id,"cursor":cursor}))
                    .await;
                assert_eq!(result["startCursor"], cursor);
                assert_eq!(result["truncated"], false);
                let bytes = decode(&result);
                cursor += bytes.len() as u64;
                assert_eq!(result["nextCursor"], cursor);
                out.extend(bytes);
                if out.windows(marker.len()).any(|w| w == marker) {
                    return (out, cursor);
                }
                assert_eq!(
                    result["terminal"]["running"],
                    true,
                    "shell exited: {result:?} {}",
                    String::from_utf8_lossy(&out)
                );
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("terminal did not emit expected bytes")
    }

    async fn exited(&self, id: &Value) -> Value {
        timeout(LIMIT, async {
            loop {
                let result = self.ok("terminal.list", json!({})).await;
                let session = result["terminals"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|s| &s["terminalId"] == id)
                    .unwrap();
                if session["running"] == false {
                    return session.clone();
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("shell did not exit")
    }
}

fn decode(result: &Value) -> Vec<u8> {
    STANDARD
        .decode(result["dataBase64"].as_str().unwrap())
        .unwrap()
}

#[tokio::test]
async fn real_tty_resizes_replays_and_retains_exit_until_closed() {
    let scratch = tempdir().unwrap();
    let dir = scratch.path().canonicalize().unwrap();
    let project_dir = dir.join("project with spaces");
    let server = Server::start(&dir).await;
    let mut api = server.api.clone();
    let project = api.register(&project_dir, true).await;
    let params = json!({"projectId":project,"requestId":"open","rows":29,"columns":95});
    let shell = api.ok("terminal.open", params.clone()).await;
    assert_eq!(api.ok("terminal.open", params).await, shell);
    let id = &shell["terminalId"];
    assert!(id.is_string());
    assert_eq!(shell["running"], true);
    api.input(
        id,
        b"test -t 0 && test -t 1 && test -t 2 && stty size; pwd; env; printf 'tty-%s\\n' ready\n",
    )
    .await;
    let (first, cursor) = api.read_until(id, 0, b"tty-ready").await;
    let text = String::from_utf8(first).unwrap();
    assert!(text.contains("29 95"), "{text}");
    assert!(text.contains(project_dir.to_str().unwrap()));
    assert!(!text.contains(SAMPLE));
    assert!(!text.contains(&api.token));
    assert!(!project_dir.join("unexpected").exists());

    api.ok(
        "terminal.resize",
        json!({"terminalId":id,"columns":121,"rows":34}),
    )
    .await;
    let command =
        b"printf x >>written; stty size; printf '\\000\\377\\n'; printf 'later-%s\\n' output\n";
    let input = json!({"requestId":"once","terminalId":id,"dataBase64":STANDARD.encode(command)});
    api.ok("terminal.input", input.clone()).await;
    // There is no attachment lifetime tied to a socket. Discard the HTTP
    // connection pool, reattach with the same identity and retry the write.
    api.client = client();
    api.ok("terminal.input", input).await;
    assert_eq!(
        api.request(
            "terminal.input",
            json!({"requestId":"once","terminalId":id,"dataBase64":"Cg=="}),
            409
        )
        .await["error"]["code"],
        "request_conflict"
    );
    let (second, next) = api.read_until(id, cursor, b"later-output").await;
    assert!(second.windows(6).any(|s| s == b"34 121"));
    assert!(second.windows(2).any(|s| s == [0, 255]));
    let replay = api
        .ok(
            "terminal.read",
            json!({"terminalId":id,"cursor":cursor,"limit":next-cursor}),
        )
        .await;
    assert_eq!(decode(&replay), second);
    assert_eq!(replay["terminal"]["rows"], 34);
    assert_eq!(replay["terminal"]["columns"], 121);
    api.input(id, b"exit 7\n").await;
    let done = api.exited(id).await;
    assert_eq!(done["exitCode"], 7);
    assert!(done["exitSignal"].is_null());
    assert_eq!(fs::read(project_dir.join("written")).unwrap(), b"x");
    let reply = api
        .request(
            "terminal.input",
            json!({"terminalId":id,"dataBase64":"Cg=="}),
            409,
        )
        .await;
    assert_eq!(reply["error"]["code"], "terminal_exited");
    api.ok("terminal.close", json!({"terminalId":id})).await;
    assert_eq!(
        api.ok("terminal.list", json!({})).await["terminals"],
        json!([])
    );
    api.request("terminal.read", json!({"terminalId":id}), 404)
        .await;
    server.shutdown().await;
}

#[tokio::test]
async fn replay_is_bounded_reports_lost_bytes_and_validates_each_frame() {
    let scratch = tempdir().unwrap();
    let server = Server::start(scratch.path()).await;
    let api = &server.api;
    let project = api.register(&scratch.path().join("project"), true).await;
    for extra in [
        json!({"columns":0}),
        json!({"rows":1001}),
        json!({"cwd":"/"}),
        json!({"command":"env"}),
    ] {
        let mut p = extra;
        p["projectId"] = project.clone();
        api.request("terminal.open", p, 400).await;
    }
    let id = api.open(&project).await;
    for data in [String::new(), "%".into(), STANDARD.encode(vec![0; 16385])] {
        api.request(
            "terminal.input",
            json!({"terminalId":id,"dataBase64":data}),
            400,
        )
        .await;
    }
    for p in [
        json!({"terminalId":id,"limit":0}),
        json!({"terminalId":id,"limit":65537}),
        json!({"terminalId":id,"cursor":999999}),
    ] {
        api.request("terminal.read", p, 400).await;
    }
    api.request(
        "terminal.resize",
        json!({"terminalId":id,"rows":0,"columns":31}),
        400,
    )
    .await;

    api.input(
        &id,
        b"dd if=/dev/zero bs=1024 count=300 2>/dev/null; printf 'tail-%s\\n' marker; exit 0\n",
    )
    .await;
    let info = api.exited(&id).await;
    let end = info["cursor"].as_u64().unwrap();
    assert!(end >= 300 * 1024);
    assert_eq!(info["firstCursor"], end - 256 * 1024);
    let mut cursor = 0;
    let mut collected = Vec::new();
    while cursor < end {
        let r = api
            .ok(
                "terminal.read",
                json!({"terminalId":id,"cursor":cursor,"limit":17000}),
            )
            .await;
        assert_eq!(r["truncated"], cursor == 0);
        let start = cursor.max(end - 256 * 1024);
        assert_eq!(r["startCursor"], start);
        let data = decode(&r);
        assert!(!data.is_empty() && data.len() <= 17000);
        cursor = start + data.len() as u64;
        assert_eq!(r["nextCursor"], cursor);
        collected.extend(data);
    }
    assert_eq!(collected.len(), 256 * 1024);
    assert!(collected[..255 * 1024].iter().all(|b| *b == 0));
    assert!(collected.windows(11).any(|s| s == b"tail-marker"));
    let r = api
        .ok("terminal.read", json!({"terminalId":id,"cursor":end}))
        .await;
    assert_eq!(r["dataBase64"], "");
    assert_eq!(r["nextCursor"], end);
    server.shutdown().await;
}

impl Api {
    async fn grant(&self, project: &Value, scopes: Value) -> (Api, Value) {
        let reply = self
            .ok("client.issue", json!({"projectId":project,"scopes":scopes,"allowHostShell":scopes.as_array().unwrap().iter().any(|s| s=="terminal")}))
            .await;
        let mut delegated = self.clone();
        delegated.token = reply["token"].as_str().unwrap().into();
        (delegated, reply["clientId"].clone())
    }

    async fn start_processes(&self, id: &Value, path: &Path) -> Vec<Pid> {
        // This child ignores a terminal hangup. The service must stop its
        // process group explicitly, even when the shell enables job control.
        self.input(
            id,
            b"sh -c 'trap \"\" HUP; printf \"%s %s\\n\" \"$PPID\" \"$$\" > pids; exec sleep 8' & wait\n",
        )
        .await;
        timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(s) = fs::read_to_string(path.join("pids"))
                    && s.ends_with('\n')
                {
                    let pids: Vec<_> = s
                        .split_whitespace()
                        .map(|s| Pid::from_raw(s.parse().unwrap()).unwrap())
                        .collect();
                    assert_eq!(pids.len(), 2);
                    for pid in &pids {
                        assert_ne!(*pid, Pid::INIT);
                        assert!(process::test_kill_process(*pid).is_ok());
                    }
                    assert_eq!(process::getsid(Some(pids[1])).unwrap(), pids[0]);
                    return pids;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("shell and child not ready")
    }
}

async fn assert_gone(pids: &[Pid]) {
    timeout(Duration::from_secs(3), async {
        for pid in pids {
            while process::test_kill_process(*pid).is_ok() {
                // A container's PID 1 may defer reaping orphaned grandchildren.
                #[cfg(target_os = "linux")]
                if fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_pid()))
                    .is_ok_and(|v| v.contains(") Z "))
                {
                    break;
                }
                sleep(Duration::from_millis(10)).await;
            }
        }
    })
    .await
    .expect("terminal process group still running");
}

#[tokio::test]
async fn native_shell_authority_requires_a_trusted_project_and_is_isolated_per_client() {
    let scratch = tempdir().unwrap();
    let server = Server::start(scratch.path()).await;
    let api = &server.api;
    let root = scratch.path().join("trusted");
    let project = api.register(&root, true).await;
    let other = api.register(&scratch.path().join("other"), true).await;
    let untrusted = api.register(&scratch.path().join("untrusted"), false).await;
    let info = api.ok("api.list", json!({})).await;
    let terminal_methods: Vec<_> = info["methods"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["name"].as_str().unwrap().starts_with("terminal."))
        .collect();
    assert_eq!(terminal_methods.len(), 6);
    assert!(terminal_methods.iter().all(|m| m["grant"] == "terminal"));
    api.request("client.issue", json!({"scopes":["terminal"]}), 400)
        .await;
    api.request(
        "client.issue",
        json!({"scopes":["terminal"],"projectId":untrusted}),
        409,
    )
    .await;
    api.request(
        "client.issue",
        json!({"scopes":["terminal"],"projectId":project}),
        400,
    )
    .await;
    api.request("terminal.open", json!({"projectId":untrusted}), 409)
        .await;
    let (ordinary, _) = api.grant(&project, json!(["read", "run", "approve"])).await;
    for method in terminal_methods {
        ordinary
            .request(method["name"].as_str().unwrap(), json!({}), 403)
            .await;
    }

    let (client, client_id) = api.grant(&project, json!(["terminal"])).await;
    let (sibling, _) = api.grant(&project, json!(["terminal"])).await;
    client
        .request("terminal.open", json!({"projectId":other}), 403)
        .await;
    client
        .request("terminal.list", json!({"projectId":other}), 403)
        .await;
    let owner_id = api.open(&other).await;
    let id = client.open(&project).await;
    client
        .request("terminal.read", json!({"terminalId":owner_id}), 404)
        .await;
    sibling
        .request("terminal.close", json!({"terminalId":id}), 404)
        .await;
    assert_eq!(
        sibling.ok("terminal.list", json!({})).await["terminals"],
        json!([])
    );
    assert_eq!(
        client.ok("terminal.list", json!({})).await["terminals"][0]["terminalId"],
        id
    );
    assert_eq!(
        api.ok("terminal.list", json!({})).await["terminals"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let pids = client.start_processes(&id, &root).await;
    api.ok("client.revoke", json!({"clientId":client_id})).await;
    assert_gone(&pids).await;
    api.request("terminal.read", json!({"terminalId":id}), 404)
        .await;
    client.request("terminal.list", json!({}), 401).await;
    assert_eq!(
        api.ok("terminal.list", json!({})).await["terminals"][0]["terminalId"],
        owner_id
    );
    server.shutdown().await;
}

#[tokio::test]
async fn close_and_shutdown_reap_process_groups_and_restart_keeps_only_receipts() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("project");
    let server = Server::start(scratch.path()).await;
    let api = &server.api;
    let project = api.register(&root, true).await;
    let session = api.open(&project).await;
    let pids = api.start_processes(&session, &root).await;
    api.ok("terminal.close", json!({"terminalId":session}))
        .await;
    assert_gone(&pids).await;
    fs::remove_file(root.join("pids")).unwrap();
    let open = json!({"projectId":project,"requestId":"durable-open"});
    let shell = api.ok("terminal.open", open.clone()).await;
    let id = &shell["terminalId"];
    let data = STANDARD.encode(b"printf 'private-%s\\n' sample\n");
    let params = json!({"terminalId":id,"requestId":"input","dataBase64":data});
    let ack = api.ok("terminal.input", params.clone()).await;
    assert_eq!(ack, json!({"ok":true}));
    api.read_until(id, 0, b"private-sample").await;
    let pids = api.start_processes(id, &root).await;
    server.shutdown().await;
    assert_gone(&pids).await;

    // Open only this just-stopped synthetic profile. The receipt may contain
    // a fingerprint and Ack, never keystrokes or the terminal's output.
    {
        let db = rusqlite::Connection::open_with_flags(
            scratch.path().join("profile/state.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        db.pragma_update(None, "key", "private terminal test profile")
            .unwrap();
        let persisted: i64 = db
            .query_row(
                "SELECT count(*) FROM (
                SELECT body FROM private UNION ALL SELECT body FROM records
                UNION ALL SELECT request || result FROM receipts
            ) WHERE instr(body, ?1) OR instr(body, 'private-') OR instr(body, 'dataBase64')",
                [&data],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(persisted, 0);
    }
    let next = Server::start(scratch.path()).await;
    assert_eq!(next.api.ok("terminal.open", open).await, shell);
    assert_eq!(next.api.ok("terminal.input", params).await, ack);
    assert_eq!(
        next.api.ok("terminal.list", json!({})).await["terminals"],
        json!([])
    );
    next.api
        .request("terminal.read", json!({"terminalId":id}), 404)
        .await;
    next.shutdown().await;
}

async fn empty_repository(root: &Path) {
    for (args, input) in [
        (
            vec!["init", "-q", "--template=", "--initial-branch=main"],
            "",
        ),
        (
            vec!["fast-import", "--quiet", "--done"],
            concat!(
                "commit refs/heads/main\n",
                "committer Fixture <fixture@example.invalid> 1000000000 +0000\n",
                "data 5\nbase\n\ndone\n"
            ),
        ),
    ] {
        let mut git = Command::new("/usr/bin/git")
            .current_dir(root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ALLOW_PROTOCOL", "")
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        git.stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .await
            .unwrap();
        assert!(timeout(LIMIT, git.wait()).await.unwrap().unwrap().success());
    }
}

#[tokio::test]
async fn managed_checkout_rejects_overlapping_edits_and_releases_them_on_exit() {
    let scratch = tempdir().unwrap();
    let dir = scratch.path().canonicalize().unwrap();
    let server = Server::start(&dir).await;
    let api = &server.api;
    let root = dir.join("repo");
    let project = api.register(&root, true).await;
    let nested = api.register(&root.join("nested"), true).await;
    empty_repository(&root).await;
    let thread = api
        .ok(
            "thread.start",
            json!({
                "agent":"fake","projectId":project,"access":"edit","prompt":"checkout ready",
                "location":{"kind":"newWorktree","base":"main"}
            }),
        )
        .await["threadId"]
        .clone();
    let checkout = timeout(LIMIT, async {
        loop {
            let result = api.ok("thread.read", json!({"threadId":thread})).await;
            match result["thread"]["status"].as_str().unwrap() {
                "completed" => return result["thread"]["path"].as_str().unwrap().to_owned(),
                "running" => sleep(Duration::from_millis(20)).await,
                _ => panic!("cannot prepare test worktree"),
            }
        }
    })
    .await
    .unwrap();
    assert_ne!(Path::new(&checkout), root);
    assert!(Path::new(&checkout).starts_with(&dir));
    let shell = api
        .ok(
            "terminal.open",
            json!({"projectId":project,"threadId":thread}),
        )
        .await;
    assert_eq!(shell["threadId"], thread);
    let id = &shell["terminalId"];
    api.input(id, b"pwd; printf 'inside-%s\\n' checkout\n")
        .await;
    let (bytes, _) = api.read_until(id, 0, b"inside-checkout").await;
    assert!(String::from_utf8(bytes).unwrap().contains(&checkout));
    let follow = json!({"threadId":thread,"prompt":"next"});
    assert_eq!(
        api.request("turn.start", follow.clone(), 409).await["error"]["code"],
        "busy"
    );

    let edit = json!({"projectId":project,"access":"edit","agent":"fake","prompt":"wait"});
    let local = api.ok("thread.start", edit.clone()).await;
    assert_eq!(
        api.request("terminal.open", json!({"projectId":nested}), 409)
            .await["error"]["code"],
        "busy"
    );
    api.ok("turn.cancel", local.clone()).await;
    timeout(LIMIT, async {
        while api
            .ok("thread.read", json!({"threadId":local["threadId"]}))
            .await["thread"]["status"]
            != "cancelled"
        {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    let inner = api.open(&nested).await;
    assert_eq!(
        api.request("thread.start", edit, 409).await["error"]["code"],
        "busy"
    );
    api.input(id, b"exit 0\n").await;
    api.exited(id).await;
    api.ok("turn.start", follow).await;
    // A change of local trust cannot leave a stale shell writable.
    api.ok(
        "project.bind",
        json!({"projectId":nested,"path":root.join("nested"),"trusted":false}),
    )
    .await;
    api.request("terminal.read", json!({"terminalId":inner}), 404)
        .await;
    server.shutdown().await;
}

#[tokio::test]
async fn control_c_interrupts_a_foreground_job_without_losing_the_shell() {
    let scratch = tempdir().unwrap();
    let server = Server::start(scratch.path()).await;
    let api = &server.api;
    let root = scratch.path().join("project");
    let project = api.register(&root, true).await;
    let id = api.open(&project).await;
    api.input(&id, b"sh -c 'echo $$ > foreground; exec sleep 8'\n")
        .await;
    let pid = timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(s) = fs::read_to_string(root.join("foreground"))
                && let Ok(raw) = s.trim().parse::<i32>()
            {
                break Pid::from_raw(raw).unwrap();
            }
            sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .unwrap();
    assert!(process::test_kill_process(pid).is_ok());
    api.input(&id, b"\x03").await;
    assert_gone(&[pid]).await;
    api.input(&id, b"printf 'shell-%s\\n' alive\n").await;
    api.read_until(&id, 0, b"shell-alive").await;
    api.input(&id, b"kill -KILL $$\n").await;
    let done = api.exited(&id).await;
    assert_eq!(done["exitSignal"], libc::SIGKILL);
    assert!(done["exitCode"].is_null());
    server.shutdown().await;
}

#[tokio::test]
async fn a_binding_change_revokes_shell_access_and_reaps_the_old_session() {
    let scratch = tempdir().unwrap();
    let server = Server::start(scratch.path()).await;
    let api = &server.api;
    let old = scratch.path().join("app");
    let project = api.register(&old, true).await;
    fs::write(old.join("readme"), "original").unwrap();
    let (client, _) = api.grant(&project, json!(["terminal"])).await;
    let id = client.open(&project).await;
    let version = api
        .ok("file.read", json!({"projectId":project,"path":"readme"}))
        .await;
    let save =
        json!({"projectId":project,"path":"readme","version":version["version"],"text":"blocked"});
    assert_eq!(
        api.request("file.write", save, 409).await["error"]["code"],
        "busy"
    );
    let pids = client.start_processes(&id, &old).await;
    let next = scratch.path().join("next");
    fs::create_dir(&next).unwrap();
    api.ok(
        "project.bind",
        json!({"projectId":project,"path":next,"trusted":true}),
    )
    .await;
    assert_gone(&pids).await;
    client.request("terminal.list", json!({}), 401).await;
    assert_eq!(
        api.ok("terminal.list", json!({})).await["terminals"],
        json!([])
    );
    assert_eq!(fs::read_to_string(old.join("readme")).unwrap(), "original");
    server.shutdown().await;
}
