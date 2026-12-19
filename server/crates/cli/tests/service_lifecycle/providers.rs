//! Managed launch grants only explicit executables and keeps a running
//! instance's network, device and executable policy fixed until shutdown.

use super::{PASSWORD, Profile};
use serde_json::json;
use std::{
    fs::{self, Permissions},
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

fn input(profile: &Profile) -> String {
    json!({"controlKey":profile.key,"passphrase":PASSWORD}).to_string()
}

#[tokio::test]
async fn reject_untrusted_executable_paths_before_creating_a_profile() {
    let profile = Profile::new();
    let file = profile.home.path().join("provider");
    fs::write(&file, "not executable").unwrap();
    for path in ["codex", "/no/such/claude", file.to_str().unwrap(), "/tmp"] {
        assert!(
            profile
                .run("ensure", &["--codex", path], &input(&profile))
                .await
                .is_err()
        );
    }
    fs::set_permissions(&file, Permissions::from_mode(0o777)).unwrap();
    assert!(
        profile
            .run(
                "ensure",
                &["--claude", file.to_str().unwrap()],
                &input(&profile)
            )
            .await
            .is_err()
    );
    assert!(!profile.path.exists());
}

#[tokio::test]
async fn an_authenticated_attach_checks_launch_options_without_replacing_the_host() {
    let profile = Profile::new();
    let link = profile.home.path().join("current");
    symlink("/bin/sh", &link).unwrap();
    let flags = [
        "--codex",
        link.to_str().unwrap(),
        "--claude",
        "/bin/sh",
        "--provider-network",
        "--peer-bind",
        "127.0.0.1:0",
    ];
    let first = input(&profile);
    let (left, right) = tokio::join!(
        profile.run("ensure", &flags, &first),
        profile.run("ensure", &flags, &first)
    );
    let (left, right) = (left.unwrap(), right.unwrap());
    let id = left["instanceId"].as_str().unwrap();
    let auth = profile.auth().to_string();
    let bare = profile.run("ensure", &[], &auth).await.unwrap();
    let mismatch = profile.run("ensure", &flags[..4], &auth).await.unwrap_err();
    let wrong = json!({"controlKey": super::key()}).to_string();
    let denied = profile
        .run("ensure", &flags[..4], &wrong)
        .await
        .unwrap_err();
    fs::remove_file(&link).unwrap();
    symlink("/bin/ls", &link).unwrap();
    let upgraded = profile.run("ensure", &flags, &first).await.unwrap_err();
    let found = profile.discover().await;
    profile.stop(id).await.unwrap();
    assert_ne!(left["started"], right["started"]);
    for report in [right, bare, found] {
        assert_eq!(report["instanceId"], id);
        assert!(!report.to_string().contains("/bin/"));
    }
    assert!(denied.contains("authentication failed"));
    for error in [mismatch, upgraded] {
        assert!(error.contains("different launch options"));
        assert!(!error.contains("/bin/"));
    }
}

#[tokio::test]
async fn provider_metadata_reaches_the_host_without_implicitly_enabling_networking() {
    if !["/usr/bin/sandbox-exec", "/usr/bin/bwrap", "/bin/bwrap"]
        .iter()
        .any(|p| Path::new(p).is_file())
    {
        return;
    }
    let profile = Profile::new();
    let file = profile.home.path().join("version");
    fs::write(
        &file,
        "#!/bin/sh\n[ \"$1\" = --version ] || exit 1\necho codex-cli 0.100.0\n",
    )
    .unwrap();
    fs::set_permissions(&file, Permissions::from_mode(0o700)).unwrap();
    let ready = profile
        .run(
            "ensure",
            &["--codex", file.to_str().unwrap()],
            &input(&profile),
        )
        .await
        .unwrap();
    let id = ready["instanceId"].as_str().unwrap();
    let account = profile
        .api(
            id,
            "account.save",
            json!({"requestId":"create", "agent":"codex","name":"Offline"}),
        )
        .await
        .unwrap();
    let inspection = profile
        .api(
            id,
            "agent.inspect",
            json!({"agent":"codex","accountId":account["accountId"]}),
        )
        .await
        .unwrap();
    let other = profile
        .api(id, "agent.inspect", json!({"agent":"claude"}))
        .await
        .unwrap();
    profile.stop(id).await.unwrap();
    assert_eq!(inspection["version"], "0.100.0");
    assert_eq!(inspection["status"], "networkDisabled");
    assert_eq!(inspection["ready"], false);
    assert_eq!(other["status"], "notConfigured");
}
