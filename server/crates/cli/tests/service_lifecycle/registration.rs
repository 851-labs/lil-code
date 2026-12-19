//! A private socket alone cannot authorize a launch or a change of ownership.
use super::{PASSWORD, Profile, key};
use serde_json::json;
use std::{
    fs::{self, File, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
    time::{Duration, timeout},
};

#[tokio::test]
async fn a_bad_or_uncertain_greeting_does_not_disclose_credentials_or_start_a_server() {
    let profile = Profile::new();
    profile.create();
    let directory = File::open(&profile.path).unwrap();
    let db = File::create(profile.path.join("server.lock")).unwrap();
    db.set_permissions(Permissions::from_mode(0o600)).unwrap();
    let path = profile.path.join("service.sock");
    let listener = UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
    let inode = path.metadata().unwrap().ino();

    // Even a connectable socket without both locks is ambiguous.
    assert!(profile.launch().await.is_err());
    drop(
        timeout(Duration::from_secs(2), listener.accept())
            .await
            .unwrap()
            .unwrap(),
    );
    directory.try_lock().unwrap();
    db.try_lock().unwrap();
    for version in [Some(2), None] {
        let fixture = async {
            let (mut peer, _) = listener.accept().await.unwrap();
            if let Some(version) = version {
                let greeting = json!({"version":version,"deviceId":"a".repeat(64),
                    "instanceId":uuid::Uuid::new_v4().to_string(),"url":"http://127.0.0.1:1"})
                .to_string();
                peer.write_u32(greeting.len() as u32).await.unwrap();
                peer.write_all(greeting.as_bytes()).await.unwrap();
            }
            let mut byte = [0];
            assert_eq!(peer.read(&mut byte).await.unwrap(), 0);
        };
        let (result, ()) = timeout(Duration::from_secs(10), async {
            tokio::join!(profile.launch(), fixture)
        })
        .await
        .unwrap();
        assert!(result.is_err());
        assert_eq!(path.metadata().unwrap().ino(), inode);
        assert!(!profile.path.join("state.sqlite").exists());
    }
}

#[tokio::test]
async fn invalid_or_incomplete_private_input_is_rejected_before_creation() {
    let profile = Profile::new();
    for invalid in [
        json!({"controlKey":PASSWORD,"passphrase":PASSWORD}).to_string(),
        json!({"controlKey":profile.key,"passphrase":profile.key}).to_string(),
        json!({"controlKey":key(),"passphrase":"short"}).to_string(),
        json!({"controlKey":profile.key,PASSWORD:true}).to_string(),
        format!("{{\"controlKey\":\"{}\"", profile.key),
    ] {
        assert!(profile.run("ensure", &[], &invalid).await.is_err());
    }
    assert!(profile.run("ensure", &["--external"], "").await.is_err());
    assert!(
        profile
            .run("stop", &[], "")
            .await
            .unwrap_err()
            .contains("--instance")
    );
    assert!(!profile.path.exists());
}

#[tokio::test]
async fn a_failed_unlock_preserves_the_profile_and_never_returns_ready() {
    let profile = Profile::new();
    let first = profile.launch().await.unwrap();
    profile
        .stop(first["instanceId"].as_str().unwrap())
        .await
        .unwrap();
    profile.wait_vacant().await;
    let wrong = json!({"controlKey":profile.key,"passphrase":"different test password"});
    let error = profile
        .run("ensure", &[], &wrong.to_string())
        .await
        .unwrap_err();
    assert!(!error.contains("different test password"));
    profile.wait_vacant().await;
    let second = profile.launch().await.unwrap();
    profile
        .stop(second["instanceId"].as_str().unwrap())
        .await
        .unwrap();
    assert_ne!(first["instanceId"], second["instanceId"]);
    assert_eq!(first["deviceId"], second["deviceId"]);
}
