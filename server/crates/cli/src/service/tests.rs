//! No host service manager, user profile, shell environment or provider is used.
use super::{
    Config,
    files::{self, Paths, UNIT_TEXT},
    systemd::{Service, Tools},
    update,
};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::{TempDir, tempdir};
use tokio::time::{sleep, timeout};
use zeroize::Zeroizing;

const SAMPLE: &str = "service-test-only-no-credential";

fn helper(root: &Path, name: &str, body: &str) -> PathBuf {
    let path = root.join(name);
    fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

fn setup() -> (TempDir, Service) {
    let tmp = tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    let run = home.join("runtime");
    fs::create_dir(&run).unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
    let paths = Paths::new(home.clone(), run).unwrap();
    fs::create_dir(&paths.runtime).unwrap();
    fs::set_permissions(&paths.runtime, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(home.join("pid"), std::process::id().to_string()).unwrap();
    let tools = Tools {
        manager: helper(
            &home,
            "manager",
            r#"
            test "$1" = --user
            test "$2" = --no-pager
            echo "$3" >>"$HOME/actions"
            case "$3" in
              show)
                if ! test -f "$HOME/.config/systemd/user/lil-code.service"; then
                    echo LoadState=not-found; echo ActiveState=inactive; exit 4
                fi
                echo LoadState=loaded
                echo UnitFileState=enabled
                if test -f "$XDG_RUNTIME_DIR/lil-code/ready.json"; then
                    echo ActiveState=active; echo "MainPID=$(cat "$HOME/pid")"
                else
                    echo ActiveState=inactive; echo MainPID=0
                fi ;;
              start)
                test ! -e "$HOME/fail"
                if test -e "$HOME/relaunch"; then
                    if grep -q FAILED-BOOT "$HOME/.local/lib/lil-code/lil-code"; then exit 1; fi
                    touch "$HOME/start"
                    n=0
                    while ! test -e "$XDG_RUNTIME_DIR/lil-code/ready.json"; do
                        n=$((n+1)); test "$n" -lt 300; sleep 0.03
                    done
                fi ;;
              reset-failed)
                test "$#" = 4
                test "$4" = lil-code.service
                test ! -e "$XDG_RUNTIME_DIR/lil-code/ready.json"
                touch "$HOME/reset-stopped-unit" ;;
              daemon-reload|enable|disable|stop) ;;
              *) exit 4 ;;
            esac"#,
        ),
        credentials: helper(
            &home,
            "credential",
            r#"
            test -z "${LIL_CODE_TOKEN:-}"
            case "$*" in
            "--user --name=lil-code.passphrase encrypt - -")
                test "$(wc -c | tr -d ' ')" = 31
                printf fixture-encrypted ;;
            "--user --name=lil-code.passphrase decrypt - -")
                test "$(cat)" = fixture-encrypted
                printf '%s' 'synthetic-unlock-fixture' ;;
            *) exit 1 ;;
            esac"#,
        ),
        journal: helper(
            &home,
            "journal",
            r#"
            test "$1" = --user
            echo "Lil Code is starting"
            echo "unexpected private provider data"
            echo "Lil Code is listening on loopback"
        "#,
        ),
    };
    (tmp, Service { paths, tools })
}

fn config(service: &Service) -> Config {
    Config {
        profile: service.paths.home.join("private profile"),
        codex: None,
        claude: None,
        opencode: None,
        gemini: None,
        antigravity: None,
        gh: None,
        provider_network: false,
        peer_bind: None,
    }
}

#[test]
fn previous_installations_load_without_a_claude_path() {
    let (_tmp, service) = setup();
    let old = serde_json::to_value(config(&service)).unwrap();
    assert!(old.get("claude").is_none());
    let mut restored: Config = serde_json::from_value(old).unwrap();
    assert!(restored.claude.is_none());
    let executable = helper(&service.paths.home, "claude", "exit 1");
    restored.claude = Some(executable.clone());
    let written = serde_json::to_vec(&restored).unwrap();
    let read: Config = serde_json::from_slice(&written).unwrap();
    assert_eq!(read.claude, Some(executable));
}

#[test]
fn optional_acp_executables_stay_explicit_and_disjoint_from_network_access() {
    let (_tmp, service) = setup();
    let mut launch = config(&service);
    let unset = serde_json::to_value(&launch).unwrap();
    assert!(unset.get("gemini").is_none() && unset.get("antigravity").is_none());
    let executable = helper(&service.paths.home, "provider", "exit 1");
    launch.gemini = Some(executable.clone());
    launch.antigravity = Some(executable.clone());
    let bytes = serde_json::to_vec(&launch).unwrap();
    let restored: Config = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.gemini.as_ref(), Some(&executable));
    assert_eq!(restored.antigravity.as_ref(), Some(&executable));
    assert!(!restored.provider_network);
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o777)).unwrap();
    for path in [&mut launch.gemini, &mut launch.antigravity] {
        assert!(crate::serve::resolve_executables([path]).is_err());
    }
}

async fn running(service: &Service) -> tokio::task::JoinHandle<Result<()>> {
    let paths = Paths::new(
        service.paths.home.clone(),
        service.paths.home.join("runtime"),
    )
    .unwrap();
    let config = config(service);
    let mut handle =
        tokio::spawn(async move { paths.serve(config, Zeroizing::new(SAMPLE.into())).await });
    timeout(Duration::from_secs(10), async {
        while service
            .paths
            .healthy(Some(std::process::id()))
            .await
            .is_err()
        {
            if handle.is_finished() {
                panic!(
                    "Local test listener stopped during startup: {:?}",
                    (&mut handle).await
                );
            }
            sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    handle
}

#[tokio::test]
async fn service_install_authenticated_status_and_uninstall_preserve_profile() {
    let (_tmp, s) = setup();
    let p = &s.paths;
    let handle = running(&s).await;
    s.install(config(&s), Zeroizing::new(SAMPLE.into()), &s.tools.manager)
        .await
        .unwrap();
    assert_eq!(s.status().await.unwrap()["healthy"], true);
    assert!(!s.status().await.unwrap().to_string().contains("token"));
    let probe = helper(&p.home, "sandbox", r#"test "$1" = --die-with-parent"#);
    let diagnostics = s.diagnostics(Some(&probe)).await;
    assert_eq!(diagnostics["sandboxAvailable"], true);
    assert_eq!(diagnostics["suggestions"], json!([]));
    assert!(!diagnostics.to_string().contains(p.home.to_str().unwrap()));
    assert_eq!(s.diagnostics(None).await["sandboxAvailable"], false);
    assert!(p.healthy(Some(0)).await.is_err());
    assert!(
        s.client()
            .await
            .unwrap()
            .call("server.hello", &json!({}))
            .await
            .is_ok()
    );
    assert_eq!(
        s.logs(50).await.unwrap(),
        ["Lil Code is starting", "Lil Code is listening on loopback"]
    );
    for path in [
        p.unit.clone(),
        p.root.join("service.json"),
        p.root.join("profile.cred"),
        p.runtime.join("ready.json"),
    ] {
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        assert!(!fs::read_to_string(path).unwrap().contains(SAMPLE));
    }
    assert_eq!(
        fs::read(p.root.join("profile.cred")).unwrap(),
        b"fixture-encrypted"
    );
    assert_eq!(p.binary().metadata().unwrap().mode() & 0o777, 0o700);
    assert!(s.decrypt().await.unwrap().as_str() == "synthetic-unlock-fixture");
    assert!(!UNIT_TEXT.contains("--print-token"));
    assert!(
        s.install(config(&s), Zeroizing::new(SAMPLE.into()), &s.tools.manager)
            .await
            .is_err()
    );
    assert!(s.paths.healthy(Some(std::process::id())).await.is_ok());
    s.uninstall().await.unwrap();
    handle.await.unwrap().unwrap();
    assert!(!p.unit.exists());
    assert!(!p.binary().exists());
    assert!(!p.root.join("profile.cred").exists());
    assert!(!p.runtime.join("ready.json").exists());
    assert!(config(&s).profile.join("state.sqlite").is_file());
}

#[tokio::test]
async fn service_failed_install_only_cleans_its_own_files() {
    let (_tmp, s) = setup();
    fs::write(s.paths.home.join("fail"), "").unwrap();
    assert!(
        s.install(config(&s), Zeroizing::new(SAMPLE.into()), &s.tools.manager)
            .await
            .is_err()
    );
    assert!(!s.paths.unit.exists());
    assert!(!s.paths.binary().exists());
    assert!(!s.paths.root.join("profile.cred").exists());
    assert!(
        fs::read_to_string(s.paths.home.join("actions"))
            .unwrap()
            .contains("stop\ndisable")
    );
    fs::write(s.paths.binary(), "other executable").unwrap();
    assert!(
        s.install(config(&s), Zeroizing::new(SAMPLE.into()), &s.tools.manager)
            .await
            .is_err()
    );
    assert_eq!(fs::read(s.paths.binary()).unwrap(), b"other executable");
}

#[test]
fn service_rejects_exposed_or_redirected_private_files() {
    let (_tmp, s) = setup();
    let ready = s.paths.runtime.join("ready.json");
    fs::write(&ready, "{}").unwrap();
    fs::set_permissions(&ready, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(files::read_private(&ready, 4096).is_err());
    symlink(&ready, s.paths.runtime.join("redirected")).unwrap();
    assert!(files::regular(&s.paths.runtime.join("redirected")).is_err());
    symlink(s.paths.home.join("runtime"), s.paths.home.join(".local")).unwrap();
    assert!(s.paths.prepare(true).is_err());
    assert!(!s.paths.home.join("runtime/lib").exists());
}

async fn relaunch(service: &Service) -> Result<tokio::task::JoinHandle<Result<()>>> {
    let marker = service.paths.home.join("start");
    timeout(Duration::from_secs(10), async {
        while !marker.exists() {
            sleep(Duration::from_millis(35)).await;
        }
        fs::remove_file(marker).unwrap();
    })
    .await
    .context("Test service manager never requested a relaunch")?;
    Ok(running(service).await)
}

#[tokio::test]
async fn explicit_restart_resets_only_the_stopped_unit() {
    let (_tmp, service) = setup();
    let home = &service.paths.home;
    let binary = helper(home, "server", "exit 1");
    let original = running(&service).await;
    service
        .install(config(&service), Zeroizing::new(SAMPLE.into()), &binary)
        .await
        .unwrap();
    service.start().await.unwrap();
    let actions = home.join("actions");
    assert!(
        !fs::read_to_string(&actions)
            .unwrap()
            .contains("reset-failed")
    );

    fs::write(home.join("relaunch"), "").unwrap();
    let ((), next) = tokio::try_join!(service.restart(), relaunch(&service)).unwrap();
    original.await.unwrap().unwrap();
    let log = fs::read_to_string(actions).unwrap();
    assert!(home.join("reset-stopped-unit").is_file());
    assert!(log.contains("reset-failed\nstart\n"));
    assert_eq!(log.matches("reset-failed").count(), 1);
    service.uninstall().await.unwrap();
    next.await.unwrap().unwrap();
}

fn checksum(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    Sha256::digest(fs::read(path).unwrap())
        .iter()
        .fold(String::new(), |mut result, byte| {
            write!(&mut result, "{byte:02x}").unwrap();
            result
        })
}

#[tokio::test]
async fn trusted_service_swap_rollback_and_failed_start_restore() {
    let (_tmp, s) = setup();
    let p = &s.paths;
    let original = helper(&p.home, "original", "exit 1");
    let newer = helper(
        &p.home,
        "newer",
        &format!("echo '{}'", update::COMPATIBILITY),
    );
    let broken = helper(
        &p.home,
        "broken",
        &format!("echo '{}'\n# FAILED-BOOT", update::COMPATIBILITY),
    );
    let handle = running(&s).await;
    s.install(config(&s), Zeroizing::new(SAMPLE.into()), &original)
        .await
        .unwrap();
    let _lock = p.prepare(false).unwrap();
    let original_id = s
        .client()
        .await
        .unwrap()
        .call("server.hello", &json!({}))
        .await
        .unwrap()["deviceId"]
        .clone();
    let bad_hash = "0".repeat(64);
    assert!(
        s.replace(Some((&newer, &bad_hash)))
            .await
            .unwrap_err()
            .to_string()
            .contains("mismatch")
    );
    assert!(
        s.replace(Some((&original, &checksum(&original))))
            .await
            .is_err()
    );
    // Simulate the owner's authenticated busy response while exercising
    // the complete staging and readiness checks against its real API.
    let digest = checksum(&newer);
    let socket = p.runtime.join("stop.sock");
    let saved = p.runtime.join("saved.sock");
    fs::rename(&socket, &saved).unwrap();
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let busy = async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut peer, _) = listener.accept().await.unwrap();
        let mut message = [0u8; 43];
        peer.read_exact(&mut message).await.unwrap();
        peer.write_u8(0).await.unwrap();
    };
    let (declined, ()) = timeout(Duration::from_secs(10), async {
        tokio::join!(s.replace(Some((&newer, &digest))), busy)
    })
    .await
    .unwrap();
    assert!(declined.unwrap_err().to_string().contains("Active work"));
    fs::rename(&saved, &socket).unwrap();
    assert!(!p.root.join("previous").exists());
    assert_eq!(checksum(&p.binary()), checksum(&original));
    assert_eq!(s.status().await.unwrap()["healthy"], true);
    fs::write(p.home.join("relaunch"), "").unwrap();
    let ((), upgraded) =
        tokio::try_join!(s.replace(Some((&newer, &digest))), relaunch(&s)).unwrap();
    handle.await.unwrap().unwrap();
    assert_eq!(checksum(&p.binary()), digest);
    let ((), rolled_back) = tokio::try_join!(s.replace(None), relaunch(&s)).unwrap();
    upgraded.await.unwrap().unwrap();
    assert_eq!(checksum(&p.binary()), checksum(&original));
    let bad_boot = checksum(&broken);
    let failed_boot = async {
        match s.replace(Some((&broken, &bad_boot))).await {
            Err(e) if e.to_string().contains("restored and healthy") => Ok(()),
            Err(e) => Err(e),
            Ok(()) => bail!("A broken update unexpectedly started"),
        }
    };
    let ((), restored) = tokio::try_join!(failed_boot, relaunch(&s)).unwrap();
    rolled_back.await.unwrap().unwrap();
    assert_eq!(checksum(&p.binary()), checksum(&original));
    assert_eq!(
        s.client()
            .await
            .unwrap()
            .call("server.hello", &json!({}))
            .await
            .unwrap()["deviceId"],
        original_id
    );
    fs::write(p.root.join("previous"), "unexpected edit").unwrap();
    assert!(
        s.replace(None)
            .await
            .unwrap_err()
            .to_string()
            .contains("mismatch")
    );
    assert_eq!(s.status().await.unwrap()["healthy"], true);
    s.uninstall().await.unwrap();
    restored.await.unwrap().unwrap();
    assert!(!p.root.join("previous").exists());
    assert!(!p.root.join("previous.sha256").exists());
}

#[tokio::test]
async fn service_health_uses_the_api_version_and_allows_new_fields() {
    use axum::{Json, Router, routing::post};
    use tokio::net::TcpListener;

    let (_tmp, service) = setup();
    for (version, healthy) in [(1, true), (2, false)] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ready = service.paths.runtime.join("ready.json");
        let details = json!({
            "pid": std::process::id(),
            "version": "0.1.1",
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "token": "service-fixture"
        });
        fs::write(&ready, details.to_string()).unwrap();
        fs::set_permissions(&ready, fs::Permissions::from_mode(0o600)).unwrap();
        let router = Router::new().route(
            "/v1/server.hello",
            post(move || async move {
                Json(json!({
                    "version": version,
                    "deviceId": "fixture",
                    "capabilities": [],
                    "maxRequestBytes": 1048576,
                    "newField": true
                }))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let result = service.paths.healthy(Some(std::process::id())).await;
        server.abort();
        assert_eq!(result.is_ok(), healthy, "version {version}");
    }
}

#[tokio::test]
async fn incomplete_and_incorrect_stop_requests_leave_the_fixture_running() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::UnixStream,
    };

    let (_tmp, service) = setup();
    let handle = running(&service).await;
    let pid = std::process::id();
    let socket = service.paths.runtime.join("stop.sock");

    // Tokens are 43 URL-safe base64 characters. A short prefix and a full
    // invalid token should both close silently, without stopping the API.
    let invalid = [b'!'; 43];
    for length in [1, invalid.len()] {
        let mut peer = UnixStream::connect(&socket).await.unwrap();
        peer.write_all(&invalid[..length]).await.unwrap();
        peer.shutdown().await.unwrap();
        let mut reply = [0];
        let bytes = timeout(Duration::from_secs(3), peer.read(&mut reply))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bytes, 0);
        assert!(service.paths.healthy(Some(pid)).await.is_ok());
    }

    service.paths.request_stop(pid).await.unwrap();
    handle.await.unwrap().unwrap();
}
