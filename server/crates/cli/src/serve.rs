//! Server launch options, foreground startup and signal-driven shutdown.

use anyhow::{Result, ensure};
use clap::Args;
use lil_code::{Control, Loopback, Providers};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{self, IsTerminal, Write},
    net::SocketAddr,
    path::PathBuf,
};
use tokio::signal::unix::{Signal, SignalKind, signal};
use zeroize::Zeroizing;

#[derive(Args)]
pub(crate) struct Options {
    #[arg(long)]
    profile: PathBuf,
    #[arg(long, default_value_t = 0)]
    port: u16,
    #[arg(long)]
    passphrase_stdin: bool,
    /// Include the process-scoped owner token in the startup response
    #[arg(long)]
    print_token: bool,
    #[command(flatten)]
    launch: Launch,
    /// Unlock an existing profile without opening any peer transport
    #[arg(long, conflicts_with = "peer_bind")]
    offline: bool,
}

/// Explicit operator choices shared by foreground and profile-managed servers.
/// Only the private local control channel carries these settings.
#[derive(Args, Default, Deserialize, PartialEq, Serialize)]
#[group(skip)]
#[serde(deny_unknown_fields)]
pub(crate) struct Launch {
    /// Trusted Claude Code for chat with macOS Keychain or a separate Linux sign-in
    #[arg(long)]
    claude: Option<PathBuf>,
    /// Trusted Codex executable. Use a local sign-in for chat or an API key for project access
    #[arg(long)]
    codex: Option<PathBuf>,
    /// Trusted OpenCode v2 executable for an account with an OpenAI API key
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
    /// Trusted GitHub CLI for pull requests. Also needs --provider-network.
    #[arg(long)]
    gh: Option<PathBuf>,
    /// Permit network access to configured provider process trees
    #[arg(long)]
    provider_network: bool,
    /// Direct device transport, defaults to a persistent loopback UDP port
    #[arg(long)]
    pub(crate) peer_bind: Option<SocketAddr>,
}

impl Launch {
    pub(crate) fn providers(&self) -> Providers {
        Providers {
            claude: self.claude.clone(),
            codex: self.codex.clone(),
            opencode: self.opencode.clone(),
            gemini: self.gemini.clone(),
            antigravity: self.antigravity.clone(),
            gh: self.gh.clone(),
            network: self.provider_network,
        }
    }

    // Resolve trusted paths before changing into a managed profile. Comparing
    // resolved paths also detects a symlink retargeted during an upgrade.
    pub(crate) fn resolve(&mut self) -> Result<()> {
        resolve_executables([
            &mut self.claude,
            &mut self.codex,
            &mut self.opencode,
            &mut self.gemini,
            &mut self.antigravity,
            &mut self.gh,
        ])
    }
}

pub(crate) fn resolve_executables<const N: usize>(paths: [&mut Option<PathBuf>; N]) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    for path in paths.into_iter().flatten() {
        ensure!(path.is_absolute(), "Use absolute provider executable paths");
        let resolved = path.canonicalize()?;
        let meta = resolved.metadata()?;
        ensure!(
            meta.is_file()
                && meta.mode() & 0o111 != 0
                && meta.mode() & 0o022 == 0
                && (meta.uid() == 0 || meta.uid() == rustix::process::geteuid().as_raw()),
            "Use a trusted executable owned by you or root without group or public writes"
        );
        *path = resolved;
    }
    Ok(())
}

impl Options {
    pub(crate) async fn execute(mut self) -> Result<()> {
        ensure!(
            self.print_token || io::stderr().is_terminal(),
            "Use --print-token with a private pipe for non-interactive startup"
        );
        resolve_executables([&mut self.launch.gemini, &mut self.launch.antigravity])?;
        let passphrase = passphrase(self.passphrase_stdin)?;
        let (router, token, control) = lil_code::open(
            &self.profile,
            &passphrase,
            self.launch.providers(),
            self.launch.peer_bind,
            self.offline,
        )
        .await?;
        drop(passphrase);
        let server = Loopback::bind(router, self.port).await?;
        let terminate = signal(SignalKind::terminate())?;
        announce(server.address(), token, self.print_token)?;
        server.serve(shutdown(terminate, control)).await?;
        Ok(())
    }
}

fn passphrase(from_stdin: bool) -> Result<Zeroizing<String>> {
    if !from_stdin {
        return Ok(Zeroizing::new(rpassword::prompt_password(
            "Profile passphrase: ",
        )?));
    }
    if io::stdin().is_terminal() {
        return crate::input::hidden_line("Profile passphrase: ");
    }
    // Read one line. A launcher may keep its pipe open for the server lifetime.
    let mut line = Zeroizing::new(String::new());
    io::stdin().read_line(&mut line)?;
    while matches!(line.as_bytes().last(), Some(b'\n' | b'\r')) {
        line.pop();
    }
    Ok(line)
}

fn announce(address: SocketAddr, token: String, as_json: bool) -> Result<()> {
    let url = format!("http://{address}");
    let token = Zeroizing::new(token);
    if as_json {
        let mut out = io::stdout().lock();
        writeln!(out, "{}", json!({"url": url, "token": token.as_str()}))?;
        out.flush()?;
    } else {
        eprintln!(
            "Lil Code at {url}\nSession token (private): {}",
            token.as_str()
        );
    }
    Ok(())
}

async fn shutdown(mut terminate: Signal, control: Control) {
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
    control.shutdown().await;
}
