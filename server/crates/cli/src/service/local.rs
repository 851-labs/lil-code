//! Lifecycle commands accept private input through a pipe. A caller with
//! an HTTP token may check a running server but cannot manage its process.

mod channel;
mod host;
mod profile;

use crate::serve::Launch;
use anyhow::{Context, Result, anyhow, bail, ensure};
use channel::{Action, Credentials, Greeting, Reply, Request};
use clap::Args;
pub(super) use host::host;
use lil_code_client::{Client, Error};
use lil_code_protocol::{
    Hello,
    methods::{CLIENT_CURRENT, THREAD_LIST, THREAD_READ},
};
use profile::{Profile, State};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use std::{
    io::{self, BufRead, IsTerminal, Read},
    path::PathBuf,
    time::Duration,
};
use tokio::{
    net::UnixStream,
    time::{sleep, timeout},
};
use zeroize::Zeroizing;

const PROBE_LIMIT: Duration = Duration::from_secs(3);
const CONTROL_LIMIT: Duration = Duration::from_secs(6);
const START_LIMIT: Duration = Duration::from_secs(20);
const MAX_INPUT: usize = 16 * 1024;

#[derive(Args)]
#[group(required = true, multiple = false)]
pub(crate) struct Location {
    /// Dedicated absolute profile path. Supply trusted executables for a new server.
    /// Pipe controlKey for ensure and include a passphrase to allow launch.
    #[arg(long)]
    profile: Option<PathBuf>,
    /// Check a known server. Pipe one private JSON line with url, token and deviceId
    #[arg(long)]
    external: bool,
}

#[derive(Args)]
pub(crate) struct Target {
    /// Private profile. Pipe the controlKey on the first line before any API input
    #[arg(long, requires = "instance")]
    profile: Option<PathBuf>,
    /// Exact instanceId reported by service ensure
    #[arg(long, requires = "profile")]
    instance: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct External {
    url: String,
    token: String,
    device_id: String,
}

// Keep the rest of stdin available for an API body. Neither a malformed
// value nor the name of an unexpected field belongs in diagnostics.
fn private_input<T: DeserializeOwned>() -> Result<T> {
    let stdin = io::stdin();
    ensure!(!stdin.is_terminal(), "Supply private JSON through a pipe");
    let mut line = Zeroizing::new(Vec::new());
    stdin
        .lock()
        .take((MAX_INPUT + 1) as u64)
        .read_until(b'\n', &mut line)?;
    ensure!(line.len() <= MAX_INPUT, "Oversized service input");
    serde_json::from_slice(&line).map_err(|_| anyhow!("Invalid private service input"))
}

impl Location {
    pub(super) async fn discover(self) -> Result<()> {
        let Some(path) = &self.profile else {
            return self.external().await;
        };
        let Some(profile) = Profile::enter(path, false)? else {
            return report("vacant");
        };
        match timeout(CONTROL_LIMIT, profile.inspect()).await?? {
            State::Vacant => report("vacant"),
            State::Stale(_) => report("stale"),
            State::Occupied => report("occupied"),
            State::Starting => report("starting"),
            State::Live(mut peer) => {
                let greeting = timeout(CONTROL_LIMIT, Greeting::receive(&mut peer)).await??;
                ready(greeting, None)
            }
        }
    }

    pub(super) async fn ensure(self, mut launch: Launch) -> Result<()> {
        let Some(path) = &self.profile else {
            ensure!(
                launch == Launch::default(),
                "Launch options require --profile"
            );
            return self.external().await;
        };
        let credentials = Credentials::read()?;
        launch.resolve()?;
        let profile = Profile::enter(path, credentials.passphrase.is_some())?
            .context("A passphrase is required to start this profile")?;
        timeout(START_LIMIT, ensure_profile(profile, credentials, launch))
            .await
            .context("Launch status unknown. Discover again before retrying")?
    }

    // Older foreground servers have no management socket. The caller must
    // already trust this endpoint and know the expected device identity.
    async fn external(self) -> Result<()> {
        let External {
            url,
            token,
            device_id,
        } = private_input()?;
        let hello = probe(&url, token).await?;
        ensure!(hello.device_id == device_id, "Unexpected server identity");
        let report = json!({
            "state": "external",
            "version": hello.version,
            "deviceId": hello.device_id,
            "url": url
        });
        println!("{report}");
        Ok(())
    }
}

async fn ensure_profile(profile: Profile, credentials: Credentials, launch: Launch) -> Result<()> {
    loop {
        match profile.inspect().await? {
            State::Starting => sleep(Duration::from_millis(40)).await,
            State::Occupied => bail!("Profile in use. Supply an explicit external session"),
            State::Live(peer) => {
                // Bare attach remains compatible with earlier managed hosts.
                let action = if launch == Launch::default() {
                    Action::Attach
                } else {
                    Action::AttachWith(launch)
                };
                let (greeting, reply) = timeout(
                    CONTROL_LIMIT,
                    request(peer, None, credentials.control_key, action),
                )
                .await??;
                ensure!(
                    matches!(reply, Reply::Attached),
                    "Service did not confirm reuse"
                );
                return ready(greeting, Some(false));
            }
            vacant @ (State::Vacant | State::Stale(_)) => {
                ensure!(
                    credentials.passphrase.is_some(),
                    "A passphrase is required to start this profile"
                );
                if let State::Stale(socket) = vacant {
                    socket.remove()?;
                }
                return ready(
                    host::launch(profile, credentials, launch).await?,
                    Some(true),
                );
            }
        }
    }
}

fn report(state: &str) -> Result<()> {
    println!("{}", json!({"state":state}));
    Ok(())
}

fn ready(greeting: Greeting, started: Option<bool>) -> Result<()> {
    let mut output = serde_json::to_value(greeting)?;
    output["state"] = json!("ready");
    if let Some(started) = started {
        output["started"] = json!(started);
    }
    println!("{output}");
    Ok(())
}

impl Target {
    pub(super) fn explicit(&self) -> bool {
        self.profile.is_some() || self.instance.is_some()
    }

    async fn command(self, action: Action) -> Result<(Greeting, Reply)> {
        let path = self.profile.context("Missing --profile")?;
        let id = self.instance.context("Missing --instance")?;
        let credentials = Credentials::read()?;
        ensure!(
            credentials.passphrase.is_none(),
            "Supply only the controlKey"
        );
        let profile = Profile::enter(&path, false)?.context("No managed service")?;
        timeout(CONTROL_LIMIT, async {
            let State::Live(peer) = profile.inspect().await? else {
                bail!("No running managed instance");
            };
            request(peer, Some(&id), credentials.control_key, action).await
        })
        .await
        .context("Service did not confirm the operation. Discover again")?
    }

    pub(super) async fn stop(self) -> Result<()> {
        let (_, reply) = self.command(Action::Stop).await?;
        ensure!(
            matches!(reply, Reply::Stopped),
            "Service did not confirm shutdown"
        );
        report("stopped")
    }

    pub(super) async fn client(self) -> Result<Client> {
        let (greeting, reply) = self.command(Action::Api).await?;
        let Reply::Session(mut token) = reply else {
            bail!("Service did not provide an API session");
        };
        Ok(Client::new(&greeting.url, std::mem::take(&mut *token))?)
    }
}

async fn request(
    mut peer: UnixStream,
    expected: Option<&str>,
    key: Zeroizing<String>,
    action: Action,
) -> Result<(Greeting, Reply)> {
    let greeting = Greeting::receive(&mut peer).await?;
    ensure!(
        expected.is_none_or(|id| id == greeting.instance_id),
        "Managed instance changed"
    );
    let request = Request {
        instance_id: greeting.instance_id.clone(),
        control_key: key,
        action,
    };
    channel::send(&mut peer, &request).await?;
    match channel::receive(&mut peer).await? {
        Reply::Denied => bail!("Service authentication failed"),
        Reply::DifferentOptions => bail!(
            "Running service has different launch options. Reconnect without options or explicitly stop the idle instance first"
        ),
        Reply::Busy => bail!("Service busy. Let active work finish"),
        reply => Ok((greeting, reply)),
    }
}

async fn probe(url: &str, token: String) -> Result<Hello> {
    let client = Client::new(url, token)?.with_limits(PROBE_LIMIT, 1 << 20);
    let server = timeout(PROBE_LIMIT, client.discover())
        .await
        .context("Server probe timed out")?
        .map_err(|error| match error {
            Error::UnsupportedVersion(_) => anyhow!("Incompatible HTTP API version"),
            Error::Rejected {
                status: 401 | 403, ..
            } => anyhow!("Server authentication failed"),
            _ => anyhow!("Server probe failed"),
        })?;
    ensure!(
        client.is_displayable_id(&server.hello.device_id),
        "Invalid server identity"
    );
    ensure!(
        server.supports(THREAD_LIST) && server.supports(THREAD_READ),
        "Missing required thread methods"
    );
    if let Some(grant) = server.grant {
        ensure!(grant.allows("read"), "Session lacks thread read access");
    } else {
        // A missing method is normal on earlier servers. If it is present
        // with an unknown grant or write flag, don't treat it as absent.
        ensure!(
            !server
                .catalog
                .methods
                .iter()
                .any(|m| m.name == CLIENT_CURRENT.name()),
            "Unrecognized grant discovery method"
        );
    }
    Ok(server.hello)
}
