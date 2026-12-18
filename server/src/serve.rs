//! Foreground startup and signal-driven shutdown.

use anyhow::{Result, ensure};
use clap::Args;
use lil_code::{Control, Providers};
use serde_json::json;
use std::{
    io::{self, IsTerminal, Write},
    net::SocketAddr,
    path::PathBuf,
};
use tokio::{
    net::TcpListener,
    signal::unix::{Signal, SignalKind, signal},
};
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
    /// Trusted Claude Code on macOS for chat with your local sign-in
    #[arg(long)]
    claude: Option<PathBuf>,
    /// Trusted Codex executable. Use a local sign-in for chat or an API key for project access
    #[arg(long)]
    codex: Option<PathBuf>,
    /// Trusted OpenCode v2 executable for an account with an OpenAI API key
    #[arg(long)]
    opencode: Option<PathBuf>,
    /// Trusted GitHub CLI for pull requests. Also needs --provider-network.
    #[arg(long)]
    gh: Option<PathBuf>,
    /// Permit network access to configured provider process trees
    #[arg(long)]
    provider_network: bool,
    /// Direct device transport, defaults to a persistent loopback UDP port
    #[arg(long, conflicts_with = "offline")]
    peer_bind: Option<SocketAddr>,
    /// Unlock an existing profile without opening any peer transport
    #[arg(long)]
    offline: bool,
}

impl Options {
    pub(crate) async fn execute(self) -> Result<()> {
        ensure!(
            self.print_token || io::stderr().is_terminal(),
            "Use --print-token with a private pipe for non-interactive startup"
        );
        let passphrase = passphrase(self.passphrase_stdin)?;
        let providers = Providers {
            claude: self.claude,
            codex: self.codex,
            opencode: self.opencode,
            gh: self.gh,
            network: self.provider_network,
        };
        let (router, token, control) = lil_code::open(
            &self.profile,
            &passphrase,
            providers,
            self.peer_bind,
            self.offline,
        )
        .await?;
        drop(passphrase);
        let listener = TcpListener::bind(("127.0.0.1", self.port)).await?;
        let terminate = signal(SignalKind::terminate())?;
        announce(listener.local_addr()?, token, self.print_token)?;
        axum::serve(listener, router)
            .with_graceful_shutdown(shutdown(terminate, control))
            .await?;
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
