//! Command-line entry point for the foreground server and its HTTP clients.

#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod api;
mod input;
mod login;
mod pair;
mod serve;
mod service;
mod terminal;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use lil_code_client::Client;

#[derive(Parser)]
#[command(
    version,
    about = "Local Lil Code server and public API client",
    after_help = "Connect a Codex or Claude Code account once. No project is required to chat.
Choose none, read or edit per conversation. Each edit or command needs approval.
Use login to authorize the provider CLI on a paired Linux device.

https://code.lil.tech/accounts"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Find a local server or manage the per-user Linux systemd service
    #[command(subcommand)]
    Service(service::Action),
    /// Unlock and serve a private local profile
    Serve(serve::Options),
    /// Interact with a host shell. Press Ctrl-] to detach.
    #[command(subcommand)]
    Terminal(terminal::TerminalCommand),
    /// Pair a full device using the current server's owner token
    #[command(subcommand)]
    Pair(pair::Pair),
    /// Open the browser here to authorize a paired Linux provider CLI
    Login(login::Options),
    /// Inspect the local API or connect using LIL_CODE_URL and LIL_CODE_TOKEN
    #[command(subcommand)]
    Api(api::Command),
}

fn connect() -> Result<Client> {
    let url =
        std::env::var("LIL_CODE_URL").context("Set LIL_CODE_URL to the running server's URL")?;
    // VarError::NotUnicode contains the input. Never put a bearer in an error chain.
    let token =
        std::env::var("LIL_CODE_TOKEN").map_err(|_| anyhow::anyhow!("Set LIL_CODE_TOKEN"))?;
    Ok(Client::new(&url, token)?)
}

#[tokio::main]
async fn main() -> Result<()> {
    // Private files by default, including any SQLite sidecars.
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    match Cli::parse().command {
        Command::Service(action) => service::execute(action).await,
        Command::Serve(options) => options.execute().await,
        Command::Terminal(command) => command.execute(connect()?, "lil-code").await,
        Command::Pair(command) => command.execute(connect()?).await,
        Command::Login(options) => options.execute(connect()?).await,
        Command::Api(api::Command::Export) => api::export(),
        Command::Api(api::Command::OpenApi) => api::openapi(),
        Command::Api(api::Command::Online(command)) => command.execute(connect()?).await,
    }
}
