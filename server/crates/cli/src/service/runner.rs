//! The only network endpoint is the ordinary authenticated loopback API.
//! Graceful idle stop uses a private Unix socket, invisible to API clients.
use super::{
    Config, Service,
    files::{Paths, check_dir, publish, read_private, uid},
};
use anyhow::{Context, Result, ensure};
use lil_code::{Control, Loopback};
use lil_code_client::Client;
use lil_code_protocol::{Empty, methods::SERVER_HELLO};
use serde::{Deserialize, Serialize};
use std::{env, fs, time::Duration};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    signal::unix::{Signal, SignalKind, signal},
    time::{sleep, timeout},
};
use zeroize::Zeroizing;

const START: &str = "Lil Code is starting";
const READY: &str = "Lil Code is listening on loopback";
const EXIT: &str = "Lil Code stopped";
const BUSY: &str = "Lil Code refused to stop during active work";
const ERROR: &str =
    "Lil Code startup failed. Check profile access, encrypted credential and peer address";
pub(super) const MESSAGES: &[&str] = &[START, READY, EXIT, BUSY, ERROR];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ready {
    pub(super) pid: u32,
    pub(super) version: String,
    url: String,
    token: String,
}

impl Ready {
    pub(super) fn client(self) -> Result<Client> {
        Ok(Client::new(&self.url, self.token)?)
    }
}

impl Paths {
    pub(super) fn ready(&self, pid: Option<u32>) -> Result<Ready> {
        check_dir(&self.runtime, true)?;
        let bytes = Zeroizing::new(read_private(&self.runtime.join("ready.json"), 4096)?);
        let ready: Ready = serde_json::from_slice(&bytes)?;
        ensure!(
            pid.is_none_or(|id| id != 0 && id == ready.pid),
            "Stale service readiness file"
        );
        ensure!(
            ready.version.len() <= 64
                && ready
                    .version
                    .bytes()
                    .all(|v| v.is_ascii_alphanumeric() || b".-+".contains(&v)),
            "Invalid service version"
        );
        Ok(ready)
    }

    pub(super) async fn healthy(&self, pid: Option<u32>) -> Result<Ready> {
        let ready = self.ready(pid)?;
        let client = Client::new(&ready.url, ready.token.clone())?;
        let hello = timeout(
            Duration::from_secs(3),
            client.request_json(SERVER_HELLO, &Empty {}),
        )
        .await??;
        // An additive v1 capability must not trigger an update rollback.
        ensure!(hello["version"] == 1, "Incompatible server API");
        Ok(ready)
    }

    pub(super) async fn probe(&self) -> Result<()> {
        let pid = env::var("MAINPID").ok().and_then(|s| s.parse().ok());
        timeout(Duration::from_secs(25), async {
            while self.healthy(pid).await.is_err() {
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .context("Service readiness check failed")
    }

    pub(super) async fn request_stop(&self, pid: u32) -> Result<()> {
        let ready = self.ready(Some(pid))?;
        let response = timeout(Duration::from_secs(5), async {
            let mut peer = UnixStream::connect(self.runtime.join("stop.sock")).await?;
            ensure!(peer.peer_cred()?.uid() == uid(), "Foreign service owner");
            peer.write_all(ready.token.as_bytes()).await?;
            Ok::<_, anyhow::Error>(peer.read_u8().await?)
        })
        .await
        .context("Timed out contacting the local service")??;
        ensure!(
            response == 1,
            "Active work or pairing. Wait for completion before changing this service"
        );
        Ok(())
    }

    pub(super) async fn serve(
        &self,
        mut config: Config,
        password: Zeroizing<String>,
    ) -> Result<()> {
        check_dir(&self.runtime, true)?;
        crate::serve::resolve_executables([&mut config.gemini, &mut config.antigravity])?;
        let (router, token, control) = lil_code::open(
            &config.profile,
            &password,
            lil_code::Providers {
                claude: config.claude,
                gh: config.gh,
                codex: config.codex,
                opencode: config.opencode,
                gemini: config.gemini,
                antigravity: config.antigravity,
                network: config.provider_network,
            },
            config.peer_bind,
            false,
        )
        .await?;
        drop(password);
        let server = Loopback::bind(router, 0).await?;
        let terminate = signal(SignalKind::terminate())?;
        let socket = self.runtime.join("stop.sock");
        let stop = UnixListener::bind(&socket)?;
        let path = self.runtime.join("ready.json");
        let ready = Ready {
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").into(),
            url: format!("http://{}", server.address()),
            token,
        };
        let data = Zeroizing::new(serde_json::to_vec(&ready)?);
        publish(&path, data.as_slice(), 0o600)?;
        drop(data);
        eprintln!("{READY}");
        let shutdown = wait_for_shutdown(terminate, stop, Zeroizing::new(ready.token), control);
        let result = server.serve(shutdown).await;
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(socket);
        Ok(result?)
    }
}

// Ignore foreign clients, incomplete requests and incorrect tokens without
// answering. A failed credential check must never signal a shutdown.
async fn authenticated_stop(peer: &mut UnixStream, token: &[u8]) -> bool {
    if !peer.peer_cred().is_ok_and(|cred| cred.uid() == uid()) {
        return false;
    }
    let mut presented = Zeroizing::new(vec![0u8; token.len()]);
    let read = timeout(Duration::from_secs(2), peer.read_exact(&mut presented)).await;
    matches!(read, Ok(Ok(_))) && bool::from(presented.ct_eq(token))
}

async fn wait_for_shutdown(
    mut terminate: Signal,
    stop: UnixListener,
    token: Zeroizing<String>,
    control: Control,
) {
    loop {
        let accepted = tokio::select! {
            _ = terminate.recv() => break,
            _ = tokio::signal::ctrl_c() => break,
            result = stop.accept() => result,
        };
        // A transient accept error is never a shutdown request.
        let Ok((mut peer, _)) = accepted else {
            sleep(Duration::from_millis(100)).await;
            continue;
        };
        if !authenticated_stop(&mut peer, token.as_bytes()).await {
            continue;
        }
        let idle = control.stop_if_idle().unwrap_or(false);
        let _ = peer.write_u8(u8::from(idle)).await;
        if idle {
            break;
        }
        eprintln!("{BUSY}");
    }
    control.shutdown().await;
}

impl Service {
    async fn run_profile(&self) -> Result<()> {
        check_dir(&self.paths.root, true)?;
        let config =
            serde_json::from_slice(&read_private(&self.paths.root.join("service.json"), 65536)?)?;
        let password = self.decrypt().await?;
        self.paths.serve(config, password).await
    }

    pub(super) async fn run(&self) -> Result<()> {
        eprintln!("{START}");
        // Keep startup details out of the journal.
        if self.run_profile().await.is_err() {
            eprintln!("{ERROR}");
            anyhow::bail!("Service failed")
        }
        eprintln!("{EXIT}");
        Ok(())
    }
}
