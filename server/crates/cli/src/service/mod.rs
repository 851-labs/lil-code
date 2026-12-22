//! Profile-specific commands bypass the installed Linux service entirely.
mod diagnostics;
mod files;
mod lifecycle;
mod local;
mod runner;
mod systemd;
#[cfg(test)]
mod tests;
mod update;

use crate::{api::Api, login, pair::Pair, terminal::TerminalCommand};
use anyhow::{Result, bail, ensure};
use clap::{Args, Subcommand};
use files::{Paths, uid};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, IsTerminal, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
};
use systemd::Service;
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
    /// Trusted Claude Code binary with a dedicated Linux sign-in
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    claude: Option<PathBuf>,
    /// Explicit trusted OpenCode v2 executable
    #[arg(long)]
    opencode: Option<PathBuf>,
    /// Trusted Gemini CLI for folderless chat with a separately billed Gemini API key
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    gemini: Option<PathBuf>,
    /// Trusted Antigravity CLI for folderless chat with a separately billed Gemini API key
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    antigravity: Option<PathBuf>,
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
    /// Check one private profile or an explicit external session without starting anything
    Discover(local::Location),
    /// Reuse an authenticated server or start one in a vacant private profile
    Ensure {
        #[command(flatten)]
        location: local::Location,
        #[command(flatten)]
        launch: crate::serve::Launch,
    },
    #[command(hide = true)]
    Host,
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
        #[arg(
            long,
            default_value_t = 50,
            value_parser = clap::value_parser!(u16).range(1..=500)
        )]
        lines: u16,
    },
    /// Start the installed service
    Start,
    /// Stop the named idle instance, or the installed Linux service without arguments
    Stop(local::Target),
    /// Gracefully restart an idle service
    Restart,
    /// Stop and remove the service. Preserve the encrypted profile
    Uninstall,
    /// Use the service's private session without exporting credentials
    Api {
        #[command(flatten)]
        target: local::Target,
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
        #[command(flatten)]
        target: local::Target,
        #[command(subcommand)]
        command: Pair,
    },
    /// Open the browser here to authorize a paired Linux provider CLI
    Login {
        #[command(flatten)]
        target: local::Target,
        #[command(flatten)]
        options: login::Options,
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

pub(super) async fn execute(action: Action) -> Result<()> {
    let action = match action {
        Action::Discover(location) => return location.discover().await,
        Action::Ensure { location, launch } => return location.ensure(launch).await,
        Action::Host => return local::host().await,
        Action::Stop(target) if target.explicit() => return target.stop().await,
        Action::Api { target, command } if target.explicit() => {
            return command.execute(target.client().await?).await;
        }
        Action::Login { target, options } if target.explicit() => {
            return options.execute(target.client().await?).await;
        }
        Action::Pair { target, command } if target.explicit() => {
            return command.execute(target.client().await?).await;
        }
        Action::Compatibility => {
            println!("{}", update::COMPATIBILITY);
            return Ok(());
        }
        other => other,
    };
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
        Action::Api { command, .. } => command.execute(service.client().await?).await?,
        Action::Terminal { command } => {
            command
                .execute(service.client().await?, "lil-code service")
                .await?
        }
        Action::Pair { command, .. } => command.execute(service.client().await?).await?,
        Action::Login { options, .. } => options.execute(service.client().await?).await?,
        action => change(&service, action).await?,
    }
    Ok(())
}

// Existing installations must match the managed unit. Keep the directory
// lock through the status report so a second change cannot race the read.
async fn change(service: &Service, action: Action) -> Result<()> {
    let _lock = service.paths.prepare(false)?;
    match action {
        Action::Start => service.start().await?,
        Action::Stop(_) => service.stop().await?,
        Action::Restart => service.restart().await?,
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
    Ok(())
}
