//! A real `lil-code` server on a disposable profile. Set `LIL_CODE_BIN` or
//! build the server in this checkout first.

use crate::{
    Api, Failure, Helper, Launch, MemorySecrets, Profile, ServiceState, connect_direct,
    connect_managed,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
};
use tempfile::TempDir;
use zeroize::Zeroizing;

/// Record each call the app makes in the file `LIL_RUNE_LEDGER` names, one
/// `method<TAB>outcome` line at a time. Only names and codes, never content.
pub(crate) fn ledger(method: &str, failure: Option<&Failure>) {
    let Some(path) = std::env::var_os("LIL_RUNE_LEDGER") else {
        return;
    };
    let outcome = match failure {
        None => "ok".into(),
        Some(Failure::Rejected { status, code, .. }) => format!("{status} {code}"),
        Some(other) => format!("{:?}", other.recovery()),
    };
    let mut options = std::fs::OpenOptions::new();
    let mut file = options.create(true).append(true).open(path).unwrap();
    // One write per line, so parallel tests can't interleave.
    file.write_all(format!("{method}\t{outcome}\n").as_bytes())
        .unwrap();
}

pub fn binary() -> PathBuf {
    std::env::var_os("LIL_CODE_BIN").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../server/target/debug/lil-code"),
        PathBuf::from,
    )
}

/// Start the server with an empty home folder of its own at `<dir>/home`, so
/// tests never read the person's settings or sessions.
fn spawn(dir: &Path, flags: &[&str]) -> (Child, String, String) {
    let binary = binary()
        .canonicalize()
        .expect("build the server: cargo build -p lil-code");
    let mut command = Command::new(binary);
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let identity = "[user]\n\tname = Test\n\temail = test@example.com\n";
    std::fs::write(home.join(".gitconfig"), identity).unwrap();
    let mut child = command
        .env("HOME", home)
        .args(["serve", "--passphrase-stdin", "--print-token", "--profile"])
        .arg(dir.join("profile"))
        .args(flags)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"disposable test passphrase\n")
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).expect("server ready line");
    let text = |key: &str| ready[key].as_str().unwrap().to_owned();
    (child, text("url"), text("token"))
}

/// A foreground server with an owner token and a trusted Git project.
pub struct Server {
    child: Child,
    pub url: String,
    pub token: String,
    pub dir: TempDir,
}

impl Server {
    /// Panics when the server can't start, so a missing binary fails loudly.
    pub fn start() -> Self {
        Self::with(&[])
    }

    pub fn with(flags: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (child, url, token) = spawn(dir.path(), flags);
        Self {
            child,
            url,
            token,
            dir,
        }
    }

    /// Restart the same profile with other flags.
    pub fn reopen(&mut self, flags: &[&str]) {
        self.stop();
        let (child, url, token) = spawn(self.dir.path(), flags);
        (self.child, self.url, self.token) = (child, url, token);
    }

    /// Connect with the owner token.
    pub async fn owner(&self) -> Result<Arc<Api>, Failure> {
        connect_direct(
            &self.url,
            Zeroizing::new(self.token.clone()),
            None,
            Some(self.dir.path()),
        )
        .await
    }

    /// Connect with a narrow token issued by the owner.
    pub async fn scoped(
        &self,
        scopes: &[&str],
        project: Option<&str>,
    ) -> Result<Arc<Api>, Failure> {
        let client = lil_code_client::Client::new(&self.url, self.token.clone())?;
        let issued = client
            .call(
                "client.issue",
                &json!({"requestId": crate::fresh_id(), "scopes": scopes, "projectId": project}),
            )
            .await?;
        let token = Zeroizing::new(issued["token"].as_str().unwrap().to_owned());
        connect_direct(&self.url, token, None, Some(self.dir.path())).await
    }

    /// Make a committed Git repository and return its path. Not registered yet.
    pub fn repository(&self, name: &str) -> PathBuf {
        let path = self.dir.path().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(path.join("src")).unwrap();
        std::fs::write(path.join("README.md"), "# Sample\n\nHello.\n").unwrap();
        std::fs::write(
            path.join("src/main.rs"),
            "fn main() {\n    println!(\"hi\");\n}\n",
        )
        .unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-qm",
                "Start",
            ],
        ] {
            assert!(
                Command::new("git")
                    .current_dir(&path)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        path
    }

    /// Call any method as the owner, for arranging a test.
    pub async fn call(&self, method: &str, input: Value) -> Value {
        let client = lil_code_client::Client::new(&self.url, self.token.clone()).unwrap();
        match client.call(method, &input).await {
            Ok(value) => value,
            Err(error) => panic!("{method}: {error}"),
        }
    }

    /// Register a trusted repository and return its project ID.
    pub async fn project(&self, name: &str) -> String {
        let path = self.repository(name);
        let input =
            json!({"requestId": crate::fresh_id(), "path": path, "name": name, "trusted": true});
        self.call("project.register", input).await["projectId"]
            .as_str()
            .unwrap()
            .into()
    }
}

impl Server {
    /// Stop now. Dropping does the same.
    pub fn stop(&mut self) {
        // Ask first so the profile closes cleanly.
        if let Some(pid) = rustix::process::Pid::from_raw(self.child.id() as i32) {
            rustix::process::kill_process(pid, rustix::process::Signal::TERM).ok();
        }
        self.child.wait().ok();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.stop();
        }
    }
}

/// A managed profile as the app uses it, with credentials kept in memory.
pub struct Managed {
    pub dir: TempDir,
    pub profile: Profile,
}

impl Managed {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let helper = Helper(binary().canonicalize().unwrap());
        let profile = Profile::new(
            root.join("profile"),
            helper,
            Arc::new(MemorySecrets::default()),
        );
        Self { dir, profile }
    }

    pub async fn connect(&self) -> Result<Arc<Api>, Failure> {
        connect_managed(self.profile.clone(), Launch::default(), self.dir.path(), 0).await
    }
}

impl Drop for Managed {
    /// The managed server outlives its parent by design, so a failed test
    /// would leave it running.
    fn drop(&mut self) {
        let profile = self.profile.clone();
        let stop = move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                if let Ok(ServiceState::Ready(endpoint)) = profile.discover().await {
                    profile.stop(&endpoint).await.ok();
                }
            });
        };
        std::thread::spawn(stop).join().ok();
        // It refuses to stop while a shell is open, which a failed test leaves.
        let database = self.dir.path().join("profile/state.sqlite");
        let users = Command::new("/usr/sbin/lsof")
            .arg("-t")
            .arg(database)
            .output();
        for pid in users
            .iter()
            .flat_map(|found| found.stdout.split(|byte| *byte == b'\n'))
            .filter_map(|line| std::str::from_utf8(line).ok()?.parse::<u32>().ok())
            .filter(|pid| *pid != std::process::id())
        {
            Command::new("/bin/kill").arg(pid.to_string()).status().ok();
        }
    }
}

impl Default for Managed {
    fn default() -> Self {
        Self::new()
    }
}

/// Delivers requests to the server but can swallow the replies, which is how
/// a command's outcome becomes unknown.
pub struct LossyProxy {
    pub url: String,
    lose: Arc<std::sync::atomic::AtomicBool>,
}

impl LossyProxy {
    pub async fn start(server: &Server) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let target = server.url.trim_start_matches("http://").to_owned();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let lose = Arc::new(AtomicBool::new(false));
        let flag = lose.clone();
        tokio::spawn(async move {
            while let Ok((inbound, _)) = listener.accept().await {
                let (target, flag) = (target.clone(), flag.clone());
                tokio::spawn(async move {
                    let outbound = tokio::net::TcpStream::connect(target).await.unwrap();
                    let (mut from_app, mut to_app) = inbound.into_split();
                    let (mut from_server, mut to_server) = outbound.into_split();
                    let up = tokio::spawn(async move {
                        tokio::io::copy(&mut from_app, &mut to_server).await.ok()
                    });
                    let mut chunk = vec![0; 64 << 10];
                    while let Ok(count @ 1..) = from_server.read(&mut chunk).await {
                        // The server answered, so the work is done.
                        if flag.load(Ordering::SeqCst)
                            || to_app.write_all(&chunk[..count]).await.is_err()
                        {
                            break;
                        }
                    }
                    up.abort();
                });
            }
        });
        Self { url, lose }
    }

    pub fn lose_replies(&self, lose: bool) {
        self.lose.store(lose, std::sync::atomic::Ordering::SeqCst);
    }
}
