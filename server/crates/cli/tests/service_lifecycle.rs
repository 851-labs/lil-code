//! Each operation starts a new CLI with an empty environment. Only an
//! explicit profile under a temporary directory is ever passed to a manager.
#[path = "service_lifecycle/managed.rs"]
mod managed;
#[path = "service_lifecycle/ownership.rs"]
mod ownership;
#[path = "service_lifecycle/providers.rs"]
mod providers;
#[path = "service_lifecycle/race.rs"]
mod race;
#[path = "service_lifecycle/registration.rs"]
mod registration;
mod support;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use managed::Managed;
use serde_json::{Value, json};
use std::{
    fs::{self, File, Permissions},
    os::unix::{
        fs::{PermissionsExt, symlink},
        net::UnixListener,
    },
    path::PathBuf,
    process::Stdio,
    time::Duration,
};
use support::Server;
use tempfile::TempDir;
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    time::{sleep, timeout},
};
use uuid::Uuid;

const LIMIT: Duration = Duration::from_secs(25);
const PASSWORD: &str = "temporary service test passphrase";

fn key() -> String {
    let mut bytes = [0; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

struct Profile {
    home: TempDir,
    path: PathBuf,
    key: String,
}

impl Profile {
    fn new() -> Self {
        // Short paths let tests also create raw sockets on macOS.
        let home = TempDir::new_in("/tmp").unwrap();
        let path = home.path().canonicalize().unwrap().join("profile");
        Self {
            home,
            path,
            key: key(),
        }
    }

    fn create(&self) {
        fs::create_dir(&self.path).unwrap();
        fs::set_permissions(&self.path, Permissions::from_mode(0o700)).unwrap();
    }

    async fn run(&self, command: &str, args: &[&str], input: &str) -> Result<Value, String> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lil-code"))
            .env_clear()
            .env("HOME", self.home.path())
            .env("XDG_RUNTIME_DIR", self.home.path())
            .current_dir(self.home.path())
            .args(["service", command, "--profile"])
            .arg(&self.path)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        if !input.is_empty() {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .await
                .unwrap();
        }
        let output = timeout(LIMIT, child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        for secret in [PASSWORD, &self.key] {
            assert!(!stdout.contains(secret) && !stderr.contains(secret));
        }
        if !output.status.success() {
            assert!(stdout.is_empty());
            return Err(stderr);
        }
        Ok(serde_json::from_str(&stdout).unwrap())
    }

    fn auth(&self) -> Value {
        json!({"controlKey":self.key})
    }

    async fn discover(&self) -> Value {
        self.run("discover", &[], "").await.unwrap()
    }

    async fn launch(&self) -> Result<Value, String> {
        let input = json!({"controlKey":self.key,"passphrase":PASSWORD});
        self.run("ensure", &[], &input.to_string()).await
    }

    async fn stop(&self, id: &str) -> Result<Value, String> {
        self.run("stop", &["--instance", id], &self.auth().to_string())
            .await
    }

    async fn wait_vacant(&self) {
        timeout(LIMIT, async {
            loop {
                let report = self.discover().await;
                if report["state"] == "vacant" {
                    break;
                }
                assert_eq!(report["state"], "starting");
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn simultaneous_launchers_share_one_server_even_with_a_long_profile_path() {
    let mut profile = Profile::new();
    profile.path.set_file_name("nested".repeat(25));
    assert_eq!(profile.discover().await, json!({"state":"vacant"}));
    assert!(!profile.path.exists());
    assert!(
        profile
            .run("ensure", &[], &profile.auth().to_string())
            .await
            .is_err()
    );
    assert!(!profile.path.exists());

    let (a, b, c) = tokio::join!(profile.launch(), profile.launch(), profile.launch());
    let found = profile.discover().await;
    let id = found["instanceId"].as_str().unwrap();
    let reused = profile
        .run("ensure", &[], &profile.auth().to_string())
        .await;
    assert_eq!(profile.stop(id).await.unwrap(), json!({"state":"stopped"}));
    profile.wait_vacant().await;

    let mut started = 0;
    assert_eq!(found.as_object().unwrap().len(), 5);
    assert_eq!(found["state"], "ready");
    assert_eq!(found["version"], 1);
    for result in [a, b, c] {
        let mut report = result.unwrap();
        let launched = report.as_object_mut().unwrap().remove("started").unwrap();
        started += usize::from(launched.as_bool().unwrap());
        assert_eq!(report, found);
    }
    assert_eq!(started, 1);
    let mut expected = found;
    expected["started"] = json!(false);
    assert_eq!(reused.unwrap(), expected);
}

#[tokio::test]
async fn only_ensure_repairs_a_stale_registration_after_both_locks_are_free() {
    let profile = Profile::new();
    profile.create();
    let path = profile.path.join("service.sock");
    let listener = UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
    drop(listener);
    let gate = File::open(&profile.path).unwrap();
    gate.try_lock().unwrap();
    assert_eq!(profile.discover().await["state"], "starting");
    drop(gate);
    let lock = File::create(profile.path.join("server.lock")).unwrap();
    lock.set_permissions(Permissions::from_mode(0o600)).unwrap();
    lock.try_lock().unwrap();
    assert_eq!(profile.discover().await["state"], "occupied");
    assert!(profile.launch().await.is_err());
    assert!(path.exists());
    drop(lock);
    assert_eq!(profile.discover().await["state"], "stale");
    assert!(path.exists());
    let ready = profile.launch().await.unwrap();
    profile
        .stop(ready["instanceId"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(ready["started"], true);
    assert!(!path.exists());
}

#[tokio::test]
async fn unsafe_or_ambiguous_registrations_are_left_in_place() {
    let profile = Profile::new();
    let target = profile.home.path().join("other");
    fs::create_dir(&target).unwrap();
    fs::set_permissions(&target, Permissions::from_mode(0o700)).unwrap();
    symlink(&target, &profile.path).unwrap();
    assert!(profile.launch().await.is_err());
    assert_eq!(target.read_dir().unwrap().count(), 0);
    fs::remove_file(&profile.path).unwrap();
    profile.create();
    let socket = profile.path.join("service.sock");
    fs::write(&socket, b"keep").unwrap();
    assert!(profile.launch().await.is_err());
    assert_eq!(fs::read(&socket).unwrap(), b"keep");
    fs::remove_file(&socket).unwrap();
    symlink(&target, &socket).unwrap();
    assert!(profile.launch().await.is_err());
    assert!(socket.is_symlink());
    assert!(!profile.path.join("server.lock").exists());
}

#[tokio::test]
async fn a_foreground_server_is_never_replaced_or_adopted() {
    let profile = Profile::new();
    let mut foreground = Server::spawn(Server::command(&profile.path), PASSWORD, LIMIT).await;
    let hello = foreground
        .send(&foreground.owner, "server.hello", &json!({}))
        .await;
    assert!(hello.status().is_success());
    assert_eq!(profile.discover().await["state"], "occupied");
    assert!(profile.launch().await.is_err());
    assert!(profile.stop(&Uuid::new_v4().to_string()).await.is_err());
    assert!(!profile.path.join("service.sock").exists());
    let after = foreground
        .send(&foreground.owner, "server.hello", &json!({}))
        .await;
    assert_eq!(
        after.json::<Value>().await.unwrap(),
        hello.json::<Value>().await.unwrap()
    );
    foreground.child.kill().await.unwrap();
}
