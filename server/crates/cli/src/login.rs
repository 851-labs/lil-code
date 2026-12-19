//! Authorize the official CLI on another full member. The local server
//! owns the handoff so neither OAuth URLs nor codes are printed here.

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use lil_code_client::Client;
use lil_code_protocol::{
    CancelLogin, Empty, LoginId, LoginState, StartLogin,
    methods::{REMOTE_LOGIN_CANCEL, REMOTE_LOGIN_READ, REMOTE_LOGIN_START, SERVER_HELLO},
};
use std::{process::Stdio, time::Duration};
use tokio::{process::Command, time::sleep};
use uuid::Uuid;

#[derive(Args)]
pub(crate) struct Options {
    /// Paired Linux deviceId from device.list
    #[arg(long)]
    owner: String,
    /// Named Codex or Claude accountId from account.list
    #[arg(long)]
    account: String,
}

impl Options {
    pub(crate) async fn execute(self, client: Client) -> Result<()> {
        let hello = client.request(SERVER_HELLO, &Empty {}).await?;
        ensure!(
            hello.capabilities.iter().any(|c| c == "remoteLogin"),
            "Update the local server and enable direct device sync to sign in"
        );
        let request = StartLogin {
            request_id: Uuid::new_v4().to_string(),
            owner_id: self.owner,
            account_id: self.account,
        };
        let id = client.request(REMOTE_LOGIN_START, &request).await?;
        let result = tokio::select! {
            result = watch(&client, &request, &id) => result,
            _ = tokio::signal::ctrl_c() => Err(anyhow::anyhow!("Sign-in interrupted")),
        };
        if result.is_err() {
            // Cancellation is only accepted before verification begins.
            let _ = client
                .request(
                    REMOTE_LOGIN_CANCEL,
                    &CancelLogin {
                        request_id: Uuid::new_v4().to_string(),
                        login_id: id.login_id,
                    },
                )
                .await;
        }
        result
    }
}

async fn watch(client: &Client, request: &StartLogin, id: &LoginId) -> Result<()> {
    let mut opened = false;
    loop {
        let status = client.request(REMOTE_LOGIN_READ, id).await?;
        ensure!(
            status.owner_id == request.owner_id
                && status.account_id == request.account_id
                && status.login_id == id.login_id,
            "Sign-in target changed"
        );
        let provider = match status.agent.as_str() {
            "codex" => "Codex",
            "claude" => "Claude Code",
            _ => bail!("Unsupported sign-in provider"),
        };
        match status.state {
            LoginState::Waiting if !opened => {
                let url = status
                    .launch_url
                    .as_deref()
                    .context("Missing browser launch link")?;
                eprintln!("Use this browser to authorize {provider} on the paired Linux machine.");
                open(url).await?;
                opened = true;
            }
            LoginState::Starting | LoginState::Waiting | LoginState::Verifying => {}
            LoginState::Connected => {
                println!("{provider} is connected on the paired Linux machine.");
                return Ok(());
            }
            LoginState::Cancelled => bail!("Sign-in cancelled"),
            LoginState::Expired => bail!("Sign-in expired. Start again"),
            LoginState::Failed => bail!("{}", explanation(status.error.as_deref())),
        }
        sleep(Duration::from_millis(400)).await;
    }
}

fn explanation(code: Option<&str>) -> &'static str {
    match code {
        Some("login_busy" | "login_port_busy") => "Finish the other provider sign-in first",
        Some("login_in_use") => "An existing Linux sign-in is protected and cannot be replaced",
        Some("login_unavailable") => {
            "Linux needs provider networking, Bubblewrap and the trusted native CLI"
        }
        Some("login_unsupported") => "Check the Linux server and provider CLI versions",
        Some("login_declined") => "The provider declined sign-in",
        Some("account_mismatch" | "not_found") => {
            "Select a synced subscription account without an API key"
        }
        Some("stale_group" | "forbidden") => "Pairing changed. Check device membership",
        Some("owner_unavailable") => {
            "Check that the paired Linux server is up to date and reachable"
        }
        Some("login_unconfirmed") => {
            "The connection dropped during verification. Sign-in may have completed"
        }
        _ => "The provider CLI could not confirm sign-in",
    }
}

// Even a malformed local response must never open arbitrary URLs, files,
// shell commands or app schemes. The server separately verifies the CLI URL.
fn local_launch(url: &str) -> bool {
    let Some((port, nonce)) = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.split_once("/login/"))
    else {
        return false;
    };
    port.parse::<u16>()
        .is_ok_and(|p| p >= 1024 && p.to_string() == port)
        && Uuid::try_parse(nonce).is_ok_and(|id| id.to_string() == nonce)
}

async fn open(url: &str) -> Result<()> {
    ensure!(local_launch(url), "Invalid local browser link");
    let mut browser = Command::new(if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "/usr/bin/xdg-open"
    });
    browser.env_clear();
    for key in [
        "HOME",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ] {
        if let Some(value) = std::env::var_os(key) {
            browser.env(key, value);
        }
    }
    let status = browser
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .context("Could not launch the local browser")?;
    ensure!(status.success(), "Could not open the local browser");
    Ok(())
}

#[test]
fn browser_only_opens_local_one_use_links() {
    let valid = format!("http://127.0.0.1:1455/login/{}", Uuid::new_v4());
    assert!(local_launch(&valid));
    for bad in [
        valid.replace("127.0.0.1", "example.org"),
        valid.replace("1455", "80"),
        valid.replace("1455", "1455@other:8080"),
        valid.replace("http", "file"),
        valid.replace("login", "api"),
        format!("{valid}?redirect=other"),
    ] {
        assert!(!local_launch(&bad));
    }
}
