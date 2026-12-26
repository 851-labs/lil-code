//! Only the holder of the controller credential may request shutdown of
//! its matching generation. A working HTTP session is insufficient.
use super::{LIMIT, Managed, PASSWORD, key};
use serde_json::{Value, json};
use std::{fs, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpStream, UnixStream},
    time::{sleep, timeout},
};

#[tokio::test]
async fn neither_an_api_bearer_nor_an_old_handle_can_control_the_server() {
    let mut service = Managed::start().await;
    let id = &service.id;
    let profile = &service.profile;
    let original = profile.discover().await;
    for credential in [key(), service.reader.clone()] {
        let input = json!({"controlKey":credential});
        for (action, args) in [
            ("stop", vec!["--instance", id]),
            ("api", vec!["--instance", id, "call", "server.hello"]),
            ("ensure", vec![]),
        ] {
            let error = profile
                .run(action, &args, &input.to_string())
                .await
                .unwrap_err();
            assert!(error.contains("authentication failed"));
            assert!(!error.contains(&credential));
        }
    }
    assert_eq!(profile.discover().await, original);
    assert!(
        service
            .client()
            .discover()
            .await
            .unwrap()
            .grant
            .unwrap()
            .allows("read")
    );
    let previous = id.clone();
    assert!(service.stop().await);
    service.restart().await;
    let profile = &service.profile;
    assert!(
        profile
            .stop(&previous)
            .await
            .unwrap_err()
            .contains("instance changed")
    );
    assert!(
        profile
            .api(&previous, "server.hello", json!({}))
            .await
            .is_err()
    );
    let replacement = profile.discover().await;
    service.cleanup().await;
    assert_eq!(replacement["deviceId"], original["deviceId"]);
    assert_eq!(replacement["instanceId"], service.id);
    for file in profile.path.read_dir().unwrap() {
        let bytes = fs::read(file.unwrap().path()).unwrap();
        for secret in [PASSWORD, &profile.key, &service.reader] {
            assert!(
                !bytes
                    .windows(secret.len())
                    .any(|part| part == secret.as_bytes())
            );
        }
    }
}

async fn handshake(service: &Managed) -> UnixStream {
    let mut peer = UnixStream::connect(service.profile.path.join("service.sock"))
        .await
        .unwrap();
    let len = peer.read_u32().await.unwrap() as usize;
    assert!(len <= 16384);
    let mut bytes = vec![0; len];
    peer.read_exact(&mut bytes).await.unwrap();
    let hello: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(hello["instanceId"], service.id);
    peer
}

#[tokio::test]
async fn a_disconnected_controller_cannot_commit_a_partial_stop() {
    let service = Managed::start().await;
    let before = service.profile.discover().await;
    let mut peer = timeout(LIMIT, handshake(&service)).await.unwrap();
    let frame = json!({
        "action": "Stop",
        "control_key": service.profile.key,
        "instance_id": service.id,
    })
    .to_string();
    // Deliver valid JSON but cut the frame short. Only a complete request can
    // authorize a stop, even if the instance is idle and the key is correct.
    peer.write_u32(frame.len() as u32 + 1).await.unwrap();
    peer.write_all(frame.as_bytes()).await.unwrap();
    peer.shutdown().await.unwrap();
    let mut reply = Vec::new();
    timeout(LIMIT, peer.read_to_end(&mut reply))
        .await
        .unwrap()
        .unwrap();
    let after = service.profile.discover().await;
    let hello = service.api("server.hello", json!({})).await;
    service.cleanup().await;
    assert!(reply.is_empty());
    assert_eq!(before, after);
    assert_eq!(hello["deviceId"], before["deviceId"]);
}

#[tokio::test]
async fn host_rechecks_identity_and_registration_after_the_greeting() {
    let service = Managed::start().await;
    let socket = service.profile.path.join("service.sock");
    let saved = service.profile.path.join("original.sock");
    for replace in [false, true] {
        let mut peer = timeout(LIMIT, handshake(&service)).await.unwrap();
        let mut request =
            json!({"action":"Stop","control_key":service.profile.key,"instance_id":service.id});
        if replace {
            fs::rename(&socket, &saved).unwrap();
            fs::write(&socket, b"replacement").unwrap();
        } else {
            request["instance_id"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let frame = request.to_string();
        peer.write_u32(frame.len() as u32).await.unwrap();
        peer.write_all(frame.as_bytes()).await.unwrap();
        let mut response = vec![];
        timeout(LIMIT, peer.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        if replace {
            assert_eq!(fs::read(&socket).unwrap(), b"replacement");
            fs::rename(&saved, &socket).unwrap();
            assert!(response.is_empty());
        } else {
            assert_eq!(&response[4..], br#""Denied""#);
        }
        assert_eq!(service.profile.discover().await["instanceId"], service.id);
    }
    service.cleanup().await;
}

#[tokio::test]
async fn an_incomplete_upload_cannot_hold_an_idle_profile_after_stop() {
    let service = Managed::start().await;
    let addr = service.url.strip_prefix("http://").unwrap();
    let mut upload = TcpStream::connect(addr).await.unwrap();
    upload.write_all(b"POST /v1/server.hello HTTP/1.1\r\nHost: localhost\r\nExpect: 100-continue\r\nContent-Length: 2\r\n\r\n").await.unwrap();
    // Wait for acknowledgement so we know the body read really started.
    let mut upload = BufReader::new(upload);
    let mut status = String::new();
    timeout(LIMIT, upload.read_line(&mut status))
        .await
        .unwrap()
        .unwrap();
    assert!(status.starts_with("HTTP/1.1 100"));
    assert!(service.stop().await);
    service.profile.wait_vacant().await;
    drop(upload);
}

#[tokio::test]
async fn an_active_terminal_must_be_closed_before_stopping() {
    let service = Managed::start().await;
    let terminal = service
        .api(
            "terminal.open",
            json!({"requestId":"open","projectId":service.project_id}),
        )
        .await;
    let id = &terminal["terminalId"];
    let busy = !service.stop().await;
    let snapshot = service
        .api("terminal.read", json!({"terminalId":id,"cursor":0}))
        .await;
    service
        .api(
            "terminal.close",
            json!({"requestId":"close","terminalId":id}),
        )
        .await;
    service.cleanup().await;
    assert!(busy);
    assert_eq!(snapshot["terminal"]["running"], true);
}

async fn snapshot(service: &Managed, receipt: &Value, status: &str) -> Value {
    let client = service.client();
    timeout(LIMIT, async {
        loop {
            let read = client
                .call("thread.read", &json!({"threadId":receipt["threadId"]}))
                .await
                .unwrap();
            assert_eq!(read["thread"]["turnId"], receipt["turnId"]);
            if read["thread"]["status"] == status {
                return read;
            }
            sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn pending_approval_outlives_the_starting_client_and_the_receipt_survives_restart() {
    let mut service = Managed::start().await;
    let start = json!({"requestId":"start","projectId":service.project_id,
        "agent":"fake","access":"edit","prompt":"ask"});
    // The initiating CLI has exited by the time the HTTP reader connects.
    let receipt = service.api("thread.start", start.clone()).await;
    let waiting = snapshot(&service, &receipt, "waiting").await;
    assert!(!service.stop().await);
    let profile = &service.profile;
    let reuse = profile
        .run("ensure", &[], &profile.auth().to_string())
        .await
        .unwrap();
    assert_eq!(reuse["instanceId"], service.id);
    assert_eq!(reuse["started"], false);
    assert_eq!(snapshot(&service, &receipt, "waiting").await, waiting);
    let decision = json!({
        "requestId":"deny","decision":"deny",
        "threadId":receipt["threadId"],"turnId":receipt["turnId"],
        "approvalId":waiting["pending"][0]["approvalId"]
    });
    let denial = service.api("approval.respond", decision.clone()).await;
    let mut completed = snapshot(&service, &receipt, "completed").await;
    service.cleanup().await;
    service.restart().await;
    let replayed = service.api("thread.start", start).await;
    let answer = service.api("approval.respond", decision).await;
    let after = snapshot(&service, &receipt, "completed").await;
    service.cleanup().await;
    assert_eq!(replayed, receipt);
    assert_eq!(answer, denial);
    assert!(after["cursor"].is_string() && completed["cursor"].is_string());
    assert_ne!(after["cursor"], completed["cursor"]);
    completed["cursor"] = after["cursor"].clone();
    assert_eq!(after, completed);
    assert_eq!(after["turns"].as_array().unwrap().len(), 1);
}
