use reqwest::{Client, redirect::Policy};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

pub(super) struct Server {
    pub(super) process: Child,
    pub(super) owner: String,
    pub(super) base: String,
    client: Client,
}

impl Server {
    pub(super) async fn new(profile: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lil-code"))
            .env_clear()
            .env("LIL_CODE_TEST_SECRET", "test-parent-environment")
            .args(["serve", "--passphrase-stdin", "--print-token", "--profile"])
            .arg(profile)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"disposable tooling profile\n")
            .await
            .unwrap();
        let mut line = String::new();
        timeout(
            Duration::from_secs(12),
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut line),
        )
        .await
        .unwrap()
        .unwrap();
        let data: Value = serde_json::from_str(&line).unwrap();
        let base = data["url"].as_str().unwrap().to_owned();
        assert!(base.starts_with("http://127.0.0.1:"));
        Self {
            process: child,
            owner: data["token"].as_str().unwrap().into(),
            base,
            client: Client::builder()
                .timeout(Duration::from_secs(18))
                .no_proxy()
                .redirect(Policy::none())
                .build()
                .unwrap(),
        }
    }

    pub(super) async fn call(&self, who: &str, method: &str, params: Value, status: u16) -> Value {
        let reply = self
            .client
            .post(format!("{}/v1/{method}", self.base))
            .bearer_auth(who)
            .json(&params)
            .send()
            .await
            .unwrap();
        let code = reply.status().as_u16();
        let raw = reply.text().await.unwrap();
        assert!(
            !raw.contains("test-parent-environment")
                && !raw.contains("private error")
                && !raw.contains("private metadata")
        );
        let result: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(status, code, "{} {:?}", method, result["error"]);
        result
    }

    pub(super) async fn ok(&self, method: &str, params: Value) -> Value {
        self.call(&self.owner, method, params, 200).await
    }

    pub(super) async fn project(&self, path: &Path, trusted: bool) -> Value {
        let result = self
            .ok(
                "project.register",
                json!({"requestId":uuid::Uuid::new_v4().to_string(),"path":path,"trusted":trusted}),
            )
            .await;
        result["projectId"].clone()
    }
}
