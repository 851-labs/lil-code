//! Linux user service. All lifecycle changes serialize on the managed
//! directory. Nothing in this module is used by a foreground server.
mod diagnostics;
mod files;
mod runner;
mod systemd;
#[cfg(test)]
mod tests;
mod update;

use crate::{api::Api, pair::Pair, terminal::TerminalCommand};
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use files::{Paths, UNIT_TEXT, publish, regular, uid};
use lil_code_client::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::{self, DirBuilder},
    io::{self, IsTerminal, Read},
    net::SocketAddr,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};
use systemd::Service;
use tokio::time::{sleep, timeout};
use zeroize::Zeroizing;

#[derive(Args, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    /// Absolute path to a new or existing private server profile
    #[arg(long)]
    profile: PathBuf,
    /// Explicit trusted Codex executable
    #[arg(long)]
    codex: Option<PathBuf>,
    /// Explicit trusted OpenCode executable
    #[arg(long)]
    opencode: Option<PathBuf>,
    /// Trusted GitHub CLI for owner-only pull requests
    #[arg(long)]
    gh: Option<PathBuf>,
    /// Permit provider subprocess network access
    #[arg(long)]
    provider_network: bool,
    /// Direct authenticated device sync. Defaults to a persistent loopback port
    #[arg(long)]
    peer_bind: Option<SocketAddr>,
}

#[derive(Subcommand)]
pub(super) enum Action {
    /// Install, enable and start using systemd user credentials
    Install {
        #[command(flatten)]
        config: Config,
        /// Read one passphrase from a private pipe
        #[arg(long)]
        passphrase_stdin: bool,
    },
    /// Enablement, process and authenticated API health
    Status,
    /// Report health, version, private configuration and Linux sandbox availability
    #[command(alias = "diagnose")]
    Diagnostics,
    /// Install a local binary verified against an independently trusted SHA-256
    Upgrade {
        #[arg(long)]
        artifact: PathBuf,
        #[arg(long)]
        sha256: String,
    },
    /// Reinstall the retained executable and start it
    Rollback,
    /// Show recent service lifecycle messages only
    Logs {
        #[arg(long, default_value_t=50, value_parser=clap::value_parser!(u16).range(1..=500))]
        lines: u16,
    },
    /// Start the installed service
    Start,
    /// Gracefully stop an idle service
    Stop,
    /// Gracefully restart an idle service
    Restart,
    /// Stop and remove the service. Preserve the encrypted profile
    Uninstall,
    /// Use the service's private session without exporting credentials
    Api {
        #[command(subcommand)]
        command: Api,
    },
    /// Interact with a host shell. Press Ctrl-] to detach.
    Terminal {
        #[command(subcommand)]
        command: TerminalCommand,
    },
    /// Pair a device using the service's private session
    Pair {
        #[command(subcommand)]
        command: Pair,
    },
    #[command(hide = true)]
    Run,
    #[command(hide = true)]
    Probe,
    #[command(hide = true)]
    Compatibility,
}

fn passphrase(from_pipe: bool) -> Result<Zeroizing<String>> {
    let mut s = Zeroizing::new(String::new());
    if from_pipe {
        ensure!(
            !io::stdin().is_terminal(),
            "Supply a private pipe or omit --passphrase-stdin"
        );
        io::stdin().take(4099).read_to_string(&mut s)?;
        if s.ends_with('\n') {
            s.pop();
            if s.ends_with('\r') {
                s.pop();
            }
        }
    } else {
        *s = rpassword::prompt_password("Profile passphrase: ")?;
    }
    ensure!(
        (12..=4096).contains(&s.len()) && !s.contains(['\n', '\r', '\0']),
        "Use a single passphrase of 12 to 4096 bytes"
    );
    Ok(s)
}

impl Service {
    async fn status(&self) -> Result<serde_json::Value> {
        let state = self.state().await?;
        let ready = if state.state == "active" {
            self.paths.healthy(Some(state.pid)).await.ok()
        } else {
            None
        };
        Ok(json!({
            "installed":state.installed, "enabled":state.enabled,
            "state":state.state, "pid":state.pid, "healthy":ready.is_some(),
            "version":ready.as_ref().map(|r| &r.version),
            "apiVersion": ready.is_some().then_some(1),
        }))
    }

    async fn client(&self) -> Result<Client> {
        let state = self.state().await?;
        ensure!(
            state.state == "active",
            "Start the service before connecting"
        );
        self.paths.ready(Some(state.pid))?.client()
    }

    async fn start(&self) -> Result<()> {
        self.manage("start").await?;
        let state = self.state().await?;
        ensure!(state.state == "active", "Service failed to start");
        self.paths
            .healthy(Some(state.pid))
            .await
            .context("Authenticated service health check failed")?;
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        let state = self.state().await?;
        if state.stopped() {
            return Ok(());
        }
        ensure!(
            state.state == "active" && state.pid > 0,
            "Service is changing state. Retry after it settles"
        );
        self.paths.request_stop(state.pid).await?;
        timeout(Duration::from_secs(55), async {
            while !self.state().await?.stopped() {
                sleep(Duration::from_millis(150)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("Timed out waiting for a graceful stop")?
    }

    async fn install(
        &self,
        mut config: Config,
        password: Zeroizing<String>,
        executable: &Path,
    ) -> Result<()> {
        ensure!(config.profile.is_absolute(), "Use an absolute profile path");
        for path in [&config.codex, &config.opencode, &config.gh]
            .into_iter()
            .flatten()
        {
            ensure!(
                path.is_absolute() && path.is_file(),
                "Use absolute provider executable paths"
            );
        }
        let p = &self.paths;
        let _lock = p.prepare(true)?;
        ensure!(
            !self.state().await?.installed,
            "A lil-code.service unit already exists"
        );
        // systemd removes runtime files on every stop. Keep the profile on
        // persistent, independent storage even if given a path through a link.
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&config.profile)?;
        files::check_dir(&config.profile, true)?;
        config.profile = config.profile.canonicalize()?;
        let runtime_root = p.runtime.parent().unwrap().canonicalize()?;
        let managed = p.root.canonicalize()?;
        ensure!(
            !config.profile.starts_with(runtime_root)
                && !config.profile.starts_with(&managed)
                && !managed.starts_with(&config.profile),
            "Keep the profile outside the runtime and installation directories"
        );
        let binary = p.binary();
        let config_path = p.root.join("service.json");
        let credential = p.root.join("profile.cred");
        let encrypted = self.encrypt(&password).await?;
        drop(password);
        let mut installed = Vec::new();
        let result = async {
            publish(&binary, regular(executable)?, 0o700)?;
            installed.push(&binary);
            publish(&credential, encrypted.as_slice(), 0o600)?;
            installed.push(&credential);
            publish(&config_path, serde_json::to_vec(&config)?.as_slice(), 0o600)?;
            installed.push(&config_path);
            publish(&p.unit, UNIT_TEXT.as_bytes(), 0o600)?;
            installed.push(&p.unit);
            self.manage("daemon-reload").await?;
            self.manage("enable").await?;
            self.start().await
        }
        .await;
        if result.is_err() {
            if installed.contains(&&p.unit) {
                self.manage("stop")
                    .await
                    .context("Check the partially installed user service")?;
                self.manage("disable").await?;
            }
            for path in installed.into_iter().rev() {
                fs::remove_file(path)?;
            }
            self.manage("daemon-reload").await?;
        }
        result
    }

    async fn uninstall(&self) -> Result<()> {
        self.stop().await?;
        self.manage("disable").await?;
        self.forget_prior()?;
        let p = &self.paths;
        for path in [
            p.binary(),
            p.root.join("profile.cred"),
            p.root.join("service.json"),
            p.unit.clone(),
        ] {
            fs::remove_file(path)?;
        }
        self.manage("daemon-reload").await
    }
}

pub(super) async fn execute(action: Action) -> Result<()> {
    if matches!(action, Action::Compatibility) {
        println!("{}", update::COMPATIBILITY);
        return Ok(());
    }
    ensure!(
        cfg!(target_os = "linux"),
        "Service management requires Linux and systemd 256+"
    );
    ensure!(uid() != 0, "Run as an ordinary Linux user, without sudo");
    let service = Service {
        paths: Paths::current()?,
        tools: Default::default(),
    };
    match action {
        Action::Run => service.run().await?,
        Action::Probe => service.paths.probe().await?,
        Action::Install {
            config,
            passphrase_stdin,
        } => {
            service
                .install(
                    config,
                    passphrase(passphrase_stdin)?,
                    &std::env::current_exe()?,
                )
                .await?;
            println!("{}", service.status().await?);
        }
        Action::Status => println!("{}", service.status().await?),
        Action::Diagnostics => {
            let bwrap = ["/usr/bin/bwrap", "/bin/bwrap"]
                .into_iter()
                .map(Path::new)
                .find(|p| p.is_file());
            println!("{}", service.diagnostics(bwrap).await)
        }
        Action::Logs { lines } => {
            let entries = service.logs(lines).await?;
            if entries.is_empty() {
                println!("No service lifecycle messages in the last {lines} journal entries")
            }
            for line in entries {
                println!("{line}")
            }
        }
        Action::Api { command } => command.execute(service.client().await?).await?,
        Action::Terminal { command } => {
            command
                .execute(service.client().await?, "lil-code service")
                .await?
        }
        Action::Pair { command } => command.execute(service.client().await?).await?,
        action => {
            let _lock = service.paths.prepare(false)?;
            match action {
                Action::Start => service.start().await?,
                Action::Stop => service.stop().await?,
                Action::Restart => {
                    service.stop().await?;
                    service.start().await?;
                }
                Action::Uninstall => service.uninstall().await?,
                Action::Upgrade { artifact, sha256 } => {
                    service.replace(Some((&artifact, &sha256))).await?;
                    println!("{}", service.status().await?);
                }
                Action::Rollback => {
                    service.replace(None).await?;
                    println!("{}", service.status().await?);
                }
                _ => bail!("Unknown service action"),
            }
        }
    }
    Ok(())
}
