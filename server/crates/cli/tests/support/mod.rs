//! Black-box client for the integration-test executable. Each suite supplies
//! its own profile, optional scripted peers and request-specific assertions.
use reqwest::{Client, Response, Url, redirect::Policy};
use serde_json::Value;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

pub(crate) struct Server {
    pub(crate) child: Child,
    pub(crate) http: Client,
    pub(crate) base: String,
    pub(crate) owner: String,
}

impl Server {
    pub(crate) fn command(profile: &Path) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lil-code"));
        cmd.env_clear()
            .args(["serve", "--profile"])
            .arg(profile)
            .args(["--passphrase-stdin", "--print-token"]);
        cmd
    }

    pub(crate) async fn spawn(mut cmd: Command, passphrase: &str, limit: Duration) -> Self {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("start isolated lil-code server");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{passphrase}\n").as_bytes())
            .await
            .expect("send test passphrase");
        let mut line = String::new();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        timeout(limit, stdout.read_line(&mut line))
            .await
            .expect("timed out waiting for server address")
            .expect("read server startup response");
        let ready: Value = serde_json::from_str(&line).expect("parse server startup response");
        let base = ready["url"]
            .as_str()
            .unwrap()
            .trim_end_matches('/')
            .to_owned();
        // Validate the destination before sending either kind of bearer token.
        assert!(base.starts_with("http://127.0.0.1:"));
        assert_eq!(Url::parse(&base).unwrap().host_str(), Some("127.0.0.1"));
        let owner = ready["token"].as_str().unwrap().to_owned();
        assert!(!owner.is_empty(), "missing owner token");
        Self {
            child,
            http: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(limit)
                .build()
                .unwrap(),
            base,
            owner,
        }
    }

    // Return the original response for suites that check private markers on
    // the wire, unexpected status codes or provider-specific error bodies.
    pub(crate) async fn send(&self, token: &str, method: &str, params: &Value) -> Response {
        self.http
            .post(format!("{}/v1/{method}", self.base))
            .bearer_auth(token)
            .json(params)
            .send()
            .await
            .unwrap_or_else(|error| panic!("send {method}: {error}"))
    }
}
