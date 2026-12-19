//! Run the owner-selected CLI, never a command or destination from a peer.
//! A private FIFO captures the native browser launch. Provider output is
//! discarded, and the browser return goes to the live CLI's loopback only.

mod storage;
pub use storage::{Installed, Verified};

use super::{Agent, Answer, Error, challenge::Challenge};
use crate::{Providers, sandbox};
use rustix::fs::{CWD, Mode, mkfifoat};
use std::{
    fs,
    net::Ipv4Addr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use storage::Staging;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    net::unix::pipe,
    process::{Child, Command},
    time::timeout,
};
use zeroize::Zeroizing;

const START: Duration = Duration::from_secs(10);
const FINISH: Duration = Duration::from_secs(20);

/// A single Linux CLI login. Dropping it kills the sandbox and removes the
/// temporary home, including an unconfirmed or declined sign-in.
pub struct Session {
    child: Child,
    stage: Staging,
    executable: PathBuf,
    challenge: Challenge,
}

impl Session {
    /// Start only a configured native CLI, with provider networking explicitly enabled.
    pub async fn begin(agent: Agent, providers: &Providers) -> Result<Self, Error> {
        if !providers.network {
            return Err(Error::Unavailable);
        }
        let executable = match agent {
            Agent::Codex => providers.codex.as_ref(),
            Agent::Claude => providers.claude.as_ref(),
        }
        .ok_or(Error::Unavailable)?
        .canonicalize()
        .map_err(|_| Error::Unavailable)?;
        let stage = Staging::new(agent)?;
        let mut cmd = command(&stage, &executable)?;
        let pipe = browser(&stage, &mut cmd).map_err(|_| Error::Unavailable)?;
        match agent {
            Agent::Codex => {
                // Codex may cancel an older listener when it encounters a
                // conflict. Leave any sign-in already in progress alone.
                std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 1455))
                    .map_err(|_| Error::PortBusy)?;
                cmd.arg("login");
            }
            Agent::Claude => {
                cmd.args(["auth", "login", "--claudeai"]);
            }
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| Error::Unavailable)?;
        let mut line = Zeroizing::new(String::new());
        let mut reader = BufReader::new(pipe.take(8193));
        tokio::select! {
            _ = child.wait() => return Err(Error::Unavailable),
            result = timeout(START, reader.read_line(&mut line)) => {
                result.map_err(|_| Error::Unsupported)?.map_err(|_| Error::Unsupported)?;
            }
        }
        let raw = line.strip_suffix('\n').ok_or(Error::Unsupported)?;
        let challenge = Challenge::parse(agent, raw)?;
        Ok(Self {
            child,
            stage,
            executable,
            challenge,
        })
    }

    /// Forward only to the initiating paired device. This link is private,
    /// short lived and must never be stored in a receipt or a log.
    pub fn browser_request(&self) -> &str {
        &self.challenge.url
    }

    /// Reap the sandbox before reporting that a waiting login was cancelled.
    /// Dropping the session still kills the child if shutdown interrupts us.
    pub async fn cancel(mut self) {
        let _ = self.child.kill().await;
    }

    /// Deliver a matching one-use answer, wait for the CLI to redeem it
    /// and check the subscription type using the same CLI's status command.
    pub async fn finish(mut self, answer: Answer) -> Result<Verified, Error> {
        if !self.challenge.accepts(&answer) || self.child.try_wait().ok() != Some(None) {
            return Err(Error::Failed);
        }
        timeout(FINISH, async {
            callback(&self.challenge, &answer, self.stage.agent).await?;
            if !self
                .child
                .wait()
                .await
                .map_err(|_| Error::Failed)?
                .success()
            {
                return Err(Error::Failed);
            }
            verify(&self.stage, &self.executable).await
        })
        .await
        .map_err(|_| Error::Failed)??;
        Ok(Verified(self.stage))
    }
}

fn command(stage: &Staging, executable: &Path) -> Result<Command, Error> {
    let mut cmd = sandbox::command(executable, sandbox::Launch::SignIn, &stage.cwd, &stage.home)
        .map_err(|_| Error::Unavailable)?;
    cmd.env("CLAUDE_CONFIG_DIR", stage.home.join(".claude"))
        .env("NO_COLOR", "1")
        .env("TERM", "dumb");
    Ok(cmd)
}

fn browser(stage: &Staging, cmd: &mut Command) -> std::io::Result<pipe::Receiver> {
    let fifo = stage.home.join("browser");
    mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR)?;
    let receiver = pipe::OpenOptions::new()
        .read_write(true)
        .open_receiver(&fifo)?;
    let opener = stage.home.join("xdg-open");
    fs::write(
        &opener,
        "#!/bin/sh\nprintf '%s\\n' \"$1\" > \"$HOME/browser\"\n",
    )?;
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o700))?;
    cmd.env("BROWSER", opener).env("PATH", &stage.home);
    Ok(receiver)
}

async fn callback(challenge: &Challenge, answer: &Answer, agent: Agent) -> Result<(), Error> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| Error::Failed)?;
    let origin = format!("http://127.0.0.1:{}", challenge.port);
    let result = client
        .get(format!("{origin}{}", challenge.path))
        .query(&[("code", &answer.code), ("state", &answer.state)])
        .send()
        .await
        .map_err(|_| Error::Failed)?;
    if !result.status().is_success() && !result.status().is_redirection() {
        return Err(Error::Failed);
    }
    // Codex waits for a second browser request. Its redirect can contain
    // sensitive fields. Ignore the entire Location header on both providers.
    if agent == Agent::Codex && result.status().is_redirection() {
        client
            .get(format!("{origin}/success"))
            .send()
            .await
            .map_err(|_| Error::Failed)?;
    }
    Ok(())
}

// Keep status output bounded and private on both streams. Codex has printed
// its login status on stderr. Claude prints JSON that includes personal data.
async fn status_output(stream: impl tokio::io::AsyncRead) -> std::io::Result<Zeroizing<Vec<u8>>> {
    const MAX: u64 = 128 * 1024;
    let mut bytes = Zeroizing::new(Vec::new());
    tokio::pin!(stream);
    stream.take(MAX + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > MAX {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeStatus<'a> {
    logged_in: bool,
    auth_method: &'a str,
    api_provider: &'a str,
    subscription_type: &'a str,
}

async fn verify(stage: &Staging, executable: &Path) -> Result<(), Error> {
    let mut cmd = command(stage, executable)?;
    match stage.agent {
        Agent::Codex => cmd.args(["login", "status"]),
        Agent::Claude => cmd.args(["auth", "status", "--json"]),
    };
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Error::Failed)?;
    let out = child.stdout.take().ok_or(Error::Failed)?;
    let err = child.stderr.take().ok_or(Error::Failed)?;
    let (stdout, stderr, status) =
        tokio::try_join!(status_output(out), status_output(err), child.wait())
            .map_err(|_| Error::Failed)?;
    let ready = status.success()
        && match stage.agent {
            Agent::Codex => [&stdout, &stderr].iter().any(|bytes| {
                bytes
                    .split(|b| *b == b'\n')
                    .any(|line| line.trim_ascii() == b"Logged in using ChatGPT")
            }),
            Agent::Claude => serde_json::from_slice::<ClaudeStatus<'_>>(&stdout).is_ok_and(|v| {
                v.logged_in
                    && v.auth_method == "claude.ai"
                    && v.api_provider == "firstParty"
                    && matches!(
                        v.subscription_type,
                        "max" | "pro" | "ultra" | "team" | "enterprise"
                    )
            }),
        };
    ready.then_some(()).ok_or(Error::Failed)
}
