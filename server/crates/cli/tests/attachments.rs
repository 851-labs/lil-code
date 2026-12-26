//! Complete local clients using isolated profiles and synthetic fixtures only.
#[path = "support/agents.rs"]
mod agents;
mod support;
use support::Server;

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use tempfile::tempdir;
use tokio::time::{sleep, timeout};

const LIMIT: Duration = Duration::from_secs(20);
const MARKER: &str = "synthetic-attachment-test-key";

impl Server {
    async fn start(root: &Path, name: &str) -> Self {
        let mut cmd = Self::command(&root.join(name));
        cmd.arg("--codex")
            .arg(agents::fixture("codex.mjs"))
            .arg("--opencode")
            .arg(agents::fixture("opencode.mjs"));
        Self::spawn(cmd, "temporary synthetic passphrase", LIMIT).await
    }

    async fn stop(mut self) {
        self.child.kill().await.unwrap();
    }

    async fn request(&self, token: &str, method: &str, params: &Value) -> (StatusCode, Value) {
        let response = self.send(token, method, params).await;
        let status = response.status();
        let value: Value = response.json().await.unwrap();
        assert!(
            !value.to_string().contains(MARKER),
            "credential in {method}"
        );
        (status, value)
    }

    async fn expect(&self, token: &str, method: &str, params: Value, status: u16) -> Value {
        let (code, value) = self.request(token, method, &params).await;
        assert_eq!(code.as_u16(), status, "{method} {:?}", value["error"]);
        value
    }

    async fn ok(&self, method: &str, params: Value) -> Value {
        self.expect(&self.owner, method, params, 200).await
    }

    async fn project(&self, root: &Path, name: &str) -> Value {
        fs::create_dir(root.join(name)).unwrap();
        self.ok(
            "project.register",
            json!({"requestId":name,"path":root.join(name),"trusted":true}),
        )
        .await["projectId"]
            .clone()
    }

    async fn client(&self, project: &Value, name: &str, scopes: &[&str]) -> String {
        self.ok(
            "client.issue",
            json!({"requestId":name,"projectId":project,"scopes":scopes}),
        )
        .await["token"]
            .as_str()
            .unwrap()
            .into()
    }

    async fn completed(&self, id: &Value, turns: usize) -> Value {
        timeout(LIMIT, async {
            loop {
                let (code, snapshot) = self
                    .request(&self.owner, "thread.read", &json!({"threadId":id}))
                    .await;
                assert!(code == StatusCode::NOT_FOUND || code == StatusCode::OK);
                if code == StatusCode::OK {
                    let status = &snapshot["thread"]["status"];
                    assert_ne!(
                        *status, "failed",
                        "turn error {:?}",
                        snapshot["turns"][0]["error"]
                    );
                    if *status == "completed"
                        && snapshot["turns"].as_array().unwrap().len() == turns
                        && snapshot["entries"][0]["attachments"].is_array()
                    {
                        return snapshot;
                    }
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("completed thread with references")
    }
}

fn upload(project: &Value, name: &str, media: &str, data: &[u8]) -> Value {
    json!({"requestId":uuid::Uuid::new_v4().to_string(),"projectId":project,"name":name,
        "mediaType":media,"dataBase64":STANDARD.encode(data)})
}

fn png(width: u32) -> Vec<u8> {
    let mut data = Vec::new();
    png::Encoder::new(&mut data, width, 1)
        .write_header()
        .unwrap()
        .write_image_data(&vec![42; width as usize])
        .unwrap();
    data
}

// A single, constant grayscale JPEG block with minimal DC and AC tables.
fn jpeg() -> Vec<u8> {
    let mut v = vec![255, 216, 255, 219, 0, 67, 0];
    v.extend([1; 64]);
    v.extend([255, 192, 0, 11, 8, 0, 1, 0, 1, 1, 1, 17, 0, 255, 196, 0, 38]);
    for table in [0, 16] {
        v.extend([table, 1]);
        v.extend([0; 16]);
    }
    v.extend([255, 218, 0, 8, 1, 1, 0, 0, 63, 0, 63, 255, 217]);
    v
}

#[tokio::test]
async fn an_account_reader_only_sees_uploads_in_its_own_project_history() {
    let root = tempdir().unwrap();
    let host = Server::start(root.path(), "profile").await;
    let project = host.project(root.path(), "demo").await;
    let save = |name: &str| {
        host.ok(
            "account.save",
            json!({"requestId":name,"agent":"fake","name":name,"auth":"none"}),
        )
    };
    let first = &save("first").await["accountId"];
    let second = &save("second").await["accountId"];
    let issue = async |name: &str, account: &Value, scopes: &[&str]| {
        host.ok(
            "client.issue",
            json!({
                "requestId":name, "scopes":scopes, "accountId":account, "projectId":project
            }),
        )
        .await["token"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let viewer = issue("viewer", first, &["read"]).await;
    let uploader = issue("uploader", first, &["read", "run"]).await;
    let other = issue("other", second, &["read"]).await;
    let runner = issue("runner", second, &["read", "run"]).await;
    let meta = host
        .expect(
            &uploader,
            "attachment.upload",
            upload(&project, "note.txt", "text/plain", b"private"),
            200,
        )
        .await;
    let query = json!({"attachmentId":meta["attachmentId"]});
    host.expect(&uploader, "attachment.read", query.clone(), 200)
        .await;
    host.expect(&viewer, "attachment.read", query.clone(), 403)
        .await;
    let start = |account: &Value| {
        json!({
            "requestId":"send","accountId":account,"projectId":project,
            "prompt":"test","attachmentIds":[meta["attachmentId"]]
        })
    };
    let receipt = host
        .expect(&uploader, "thread.start", start(first), 200)
        .await;
    host.completed(&receipt["threadId"], 1).await;
    host.stop().await;

    let host = Server::start(root.path(), "profile").await;
    assert_eq!(
        host.expect(&viewer, "attachment.read", query.clone(), 200)
            .await["attachment"],
        meta
    );
    host.expect(&other, "attachment.read", query, 403).await;
    host.expect(&runner, "thread.start", start(second), 403)
        .await;
    host.stop().await;
}

#[tokio::test]
async fn scopes_receipts_and_turn_references_survive_restart_and_direct_replication() {
    let root = tempdir().unwrap();
    let a = Server::start(root.path(), "a").await;
    let p = a.project(root.path(), "demo").await;
    let q = a.project(root.path(), "other").await;
    let runner = a.client(&p, "runner", &["run"]).await;
    let reader = a.client(&p, "reader", &["read"]).await;
    let outsider = a.client(&q, "outside", &["read", "run"]).await;
    let data = "Unicode text ✨";
    let upload_note = upload(&p, "note.txt", "text/plain", data.as_bytes());
    for token in [&reader, &outsider] {
        a.expect(token, "attachment.upload", upload_note.clone(), 403)
            .await;
    }
    let meta = a
        .expect(&runner, "attachment.upload", upload_note.clone(), 200)
        .await;
    let id = &meta["attachmentId"];
    assert_eq!(id.as_str().unwrap().len(), 64);
    assert_eq!(meta["byteLength"], data.len());
    assert_eq!(meta["projectId"], p);
    assert!(meta.get("dataBase64").is_none() && meta.get("path").is_none());
    assert_eq!(
        meta,
        a.expect(&runner, "attachment.upload", upload_note.clone(), 200)
            .await
    );
    let mut conflict = upload_note.clone();
    conflict["name"] = json!("other.txt");
    assert_eq!(
        a.expect(&runner, "attachment.upload", conflict, 409).await["error"]["code"],
        "request_conflict"
    );
    assert_eq!(
        meta,
        a.ok(
            "attachment.upload",
            upload(&p, "note.txt", "text/plain", data.as_bytes())
        )
        .await
    );
    let query = json!({"attachmentId":id});
    for token in [&runner, &outsider] {
        a.expect(token, "attachment.read", query.clone(), 403).await;
    }
    let bytes = a
        .expect(&reader, "attachment.read", query.clone(), 200)
        .await;
    assert_eq!(bytes["attachment"], meta);
    assert_eq!(bytes["dataBase64"], STANDARD.encode(data));
    let new = json!({"requestId":"start","agent":"fake","projectId":p,"prompt":"read","attachmentIds":[id]});
    let second_runner = a.client(&p, "runner-2", &["run"]).await;
    a.expect(&second_runner, "thread.start", new.clone(), 403)
        .await;
    let mut cross = new.clone();
    cross["projectId"] = q.clone();
    a.expect(&a.owner, "thread.start", cross, 403).await;
    let receipt = a.expect(&runner, "thread.start", new.clone(), 200).await;
    let t = &receipt["threadId"];
    let first = a.completed(t, 1).await;
    assert_eq!(first["entries"][0]["text"], "read");
    assert_eq!(first["entries"][0]["attachments"], json!([meta]));
    assert!(first["entries"][1]["text"].as_str().unwrap().contains(data));
    assert!(!first.to_string().contains("dataBase64"));
    let retry = json!({"requestId":"retry","threadId":t,"turnId":receipt["turnId"]});
    a.expect(&second_runner, "turn.retry", retry.clone(), 403)
        .await;
    let retried = a.expect(&runner, "turn.retry", retry.clone(), 200).await;
    assert_eq!(retried, a.expect(&runner, "turn.retry", retry, 200).await);
    let branch = a.completed(&retried["threadId"], 1).await;
    assert_eq!(branch["entries"][0]["attachments"], json!([meta]));
    assert!(
        branch["entries"][1]["text"]
            .as_str()
            .unwrap()
            .contains(data)
    );
    let waiting = a
        .expect(
            &runner,
            "thread.start",
            json!({"projectId":p,"requestId":"wait","agent":"fake","prompt":"wait"}),
            200,
        )
        .await;
    let queue = json!({"requestId":"append","threadId":waiting["threadId"],"turnId":waiting["turnId"],"prompt":"next","attachmentIds":[id]});
    a.expect(&second_runner, "queue.add", queue.clone(), 403)
        .await;
    let queued = a.expect(&runner, "queue.add", queue, 200).await;
    let change = json!({"requestId":"change","threadId":waiting["threadId"],"queueId":queued["queueId"],"attachmentIds":[]});
    a.expect(&runner, "queue.update", change, 200).await;
    let restore = json!({"requestId":"restore","threadId":waiting["threadId"],"queueId":queued["queueId"],"attachmentIds":[id]});
    a.expect(&runner, "queue.update", restore, 200).await;
    a.expect(&runner,"turn.steer",json!({"requestId":"steer","threadId":waiting["threadId"],"turnId":waiting["turnId"],"prompt":"go"}),200).await;
    timeout(LIMIT, async {
        loop {
            let snapshot = a
                .ok("thread.read", json!({"threadId":waiting["threadId"]}))
                .await;
            if snapshot["thread"]["turnId"] == queued["queueId"]
                && snapshot["thread"]["status"] == "completed"
            {
                assert!(
                    snapshot["entries"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|i| i["turnId"] == queued["queueId"]
                            && i["attachments"] == json!([meta]))
                );
                break;
            }
            sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    let next = json!({"requestId":"next","threadId":t,"prompt":"again","attachmentIds":[id]});
    let follow = a.expect(&runner, "turn.start", next.clone(), 200).await;
    let final_state = a.completed(t, 2).await;
    assert_eq!(final_state["entries"][2]["attachments"], json!([meta]));
    a.stop().await;
    let a = Server::start(root.path(), "a").await;
    assert_eq!(
        meta,
        a.expect(&runner, "attachment.upload", upload_note, 200)
            .await
    );
    assert_eq!(receipt, a.expect(&runner, "thread.start", new, 200).await);
    assert_eq!(follow, a.expect(&runner, "turn.start", next, 200).await);
    assert_eq!(bytes, a.ok("attachment.read", query.clone()).await);
    let b = Server::start(root.path(), "b").await;
    let invite = a.ok("device.invite", json!({"requestId":"pair"})).await;
    b.ok(
        "device.join",
        json!({"requestId":"join","code":invite["code"]}),
    )
    .await;
    let replica = b.completed(t, 2).await;
    assert_eq!(replica["entries"], final_state["entries"]);
    assert!(replica["thread"]["path"].is_null());
    a.stop().await;
    assert_eq!(bytes, b.ok("attachment.read", query.clone()).await);
    b.stop().await;
    let b = Server::start(root.path(), "b").await;
    assert_eq!(bytes, b.ok("attachment.read", query).await);
    assert_eq!(b.completed(t, 2).await["entries"], final_state["entries"]);
    b.stop().await;
}

#[tokio::test]
async fn malformed_private_oversized_and_unsupported_inputs_do_not_launch() {
    let root = tempdir().unwrap();
    let a = Server::start(root.path(), "profile").await;
    let p = a.project(root.path(), "demo").await;
    a.ok(
        "account.save",
        json!({"requestId":"account","name":"Fixture","agent":"codex","credential":MARKER}),
    )
    .await;
    let valid = png(1);
    for (name, media, bytes) in [
        ("/tmp/file.txt", "text/plain", b"ok".as_slice()),
        ("../file.txt", "text/plain", b"ok"),
        ("a\\b.txt", "text/plain", b"ok"),
        ("a\u{202e}txt", "text/plain", b"ok"),
        ("ok.txt", "text/plain", b"data\x00"),
        ("ok.txt", "text/plain", b""),
        ("ok.txt", "text/plain", b"\xff"),
        ("ok.txt", "text/plain", MARKER.as_bytes()),
        (MARKER, "text/plain", b"sample"),
        ("large.txt", "text/plain", &vec![b'a'; 65537]),
        ("large.png", "image/png", &vec![1; 524289]),
        ("tall.png", "image/png", &png(2049)),
        ("bad.png", "image/png", b"\x89PNG\r\n\x1a\n"),
        ("bad.png", "image/png", &valid[..valid.len() - 1]),
        ("bad.jpg", "image/jpeg", b"\xff\xd8abc\xff\xd9"),
        ("bad.jpg", "image/jpeg", &valid),
        ("bad.png", "image/png", &jpeg()),
        ("bad.svg", "image/svg+xml", b"<svg/>"),
    ] {
        a.expect(
            &a.owner,
            "attachment.upload",
            upload(&p, name, media, bytes),
            400,
        )
        .await;
    }
    let mut malformed = upload(&p, "ok.txt", "text/plain", b"data");
    malformed["path"] = json!("/private/forbidden");
    a.expect(&a.owner, "attachment.upload", malformed.clone(), 400)
        .await;
    malformed.as_object_mut().unwrap().remove("path");
    for body in ["//X=", "%%%%", "data:text/plain;base64,SGk=", "SGk"] {
        malformed["dataBase64"] = json!(body);
        a.expect(&a.owner, "attachment.upload", malformed.clone(), 400)
            .await;
    }
    malformed["dataBase64"] = json!("x".repeat(1024 * 1024));
    a.expect(&a.owner, "attachment.upload", malformed, 413)
        .await;
    let image = a
        .ok(
            "attachment.upload",
            upload(&p, "scan.png", "image/png", &valid),
        )
        .await;
    let photo = a
        .ok(
            "attachment.upload",
            upload(&p, "photo.jpg", "image/jpeg", &jpeg()),
        )
        .await;
    for meta in [&image, &photo] {
        let read = a
            .ok(
                "attachment.read",
                json!({"attachmentId":meta["attachmentId"]}),
            )
            .await;
        assert_eq!(read["attachment"], *meta);
        for agent in ["fake", "opencode"] {
            let params = json!({"requestId":"unsupported","agent":agent,"projectId":p,"prompt":"review",
                "attachmentIds":[meta["attachmentId"]]});
            let err = a.expect(&a.owner, "thread.start", params, 400).await;
            assert_eq!(err["error"]["message"], "Image input requires Codex");
        }
    }
    let mut ids = Vec::new();
    for name in ["a.txt", "b.txt", "c.txt"] {
        ids.push(
            a.ok(
                "attachment.upload",
                upload(&p, name, "text/plain", &vec![b'a'; 65536]),
            )
            .await["attachmentId"]
                .clone(),
        );
    }
    for attachments in [
        json!([ids[0], ids[0]]),
        json!(ids),
        json!(vec![ids[0].clone(); 5]),
    ] {
        let x =
            json!({"requestId":"over","projectId":p,"prompt":"read","attachmentIds":attachments});
        a.expect(&a.owner, "thread.start", x, 400).await;
    }
    let x = json!({"requestId":"missing","projectId":p,"prompt":"read","attachmentIds":["0".repeat(64)]});
    a.expect(&a.owner, "thread.start", x, 404).await;
    assert_eq!(a.ok("thread.list", json!({})).await["threads"], json!([]));
    let thread = a
        .ok(
            "thread.start",
            json!({"requestId":"first","projectId":p,"prompt":"read","attachmentIds":[ids[0]]}),
        )
        .await;
    let t = &thread["threadId"];
    a.completed(t, 1).await;
    let x = json!({"requestId":"invalid","threadId":t,"prompt":"again","attachmentIds":[image["attachmentId"]]});
    a.expect(&a.owner, "turn.start", x, 400).await;
    assert_eq!(
        a.ok("thread.read", json!({"threadId":t})).await["turns"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    a.stop().await;
}

#[tokio::test]
async fn scripted_codex_receives_inline_image_parts_without_file_paths() {
    if !["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]
        .iter()
        .any(|p| Path::new(p).is_file())
        || !["/usr/bin/sandbox-exec", "/bin/bwrap", "/usr/bin/bwrap"]
            .iter()
            .any(|p| Path::new(p).is_file())
    {
        eprintln!("Skipping scripted Codex test, requires Node and a platform sandbox.");
        return;
    }
    let root = tempdir().unwrap();
    let a = Server::start(root.path(), "profile").await;
    let p = a.project(root.path(), "demo").await;
    let account = a
        .ok(
            "account.save",
            json!({"requestId":"account","name":"Fixture","agent":"codex","credential":MARKER}),
        )
        .await;
    let note = a
        .ok(
            "attachment.upload",
            upload(&p, "note.txt", "text/plain", b"sample"),
        )
        .await;
    let scan = a
        .ok(
            "attachment.upload",
            upload(&p, "scan.png", "image/png", &png(1)),
        )
        .await;
    let photo = a
        .ok(
            "attachment.upload",
            upload(&p, "photo.jpg", "image/jpeg", &jpeg()),
        )
        .await;
    let ids = json!([
        note["attachmentId"],
        scan["attachmentId"],
        photo["attachmentId"]
    ]);
    let start = a.ok("thread.start",json!({"requestId":"start","projectId":p,"agent":"codex","accountId":account["accountId"],
        "prompt":"inspect-inline","attachmentIds":ids})).await;
    let t = &start["threadId"];
    let snapshot = a.completed(t, 1).await;
    assert_eq!(
        snapshot["entries"][1]["text"],
        "received text, PNG and JPEG"
    );
    assert!(!snapshot.to_string().contains("base64,"));
    assert_eq!(
        snapshot["entries"][0]["attachments"],
        json!([note, scan, photo])
    );
    a.ok(
        "turn.start",
        json!({"requestId":"again","threadId":t,"prompt":"inspect-inline","attachmentIds":ids}),
    )
    .await;
    assert_eq!(
        a.completed(t, 2).await["entries"][3]["text"],
        "received text, PNG and JPEG"
    );
    assert_eq!(fs::read_dir(root.path().join("demo")).unwrap().count(), 0);
    a.stop().await;
}
