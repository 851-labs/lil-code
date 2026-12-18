//! The CLI speaks the same authenticated HTTP API as any other client.
use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    io::{self, IsTerminal, Read, Write},
    path::PathBuf,
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(version, about = "Local Lil Code server and public API client")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Unlock and serve a private local profile
    Serve {
        #[arg(long)]
        profile: PathBuf,
        #[arg(long, default_value_t = 0)]
        port: u16,
        #[arg(long)]
        passphrase_stdin: bool,
        /// Include the process-scoped owner token in the startup response
        #[arg(long)]
        print_token: bool,
        /// Explicit trusted Codex executable. Disabled when omitted
        #[arg(long)]
        codex: Option<PathBuf>,
        /// Explicit trusted OpenCode executable. Disabled when omitted
        #[arg(long)]
        opencode: Option<PathBuf>,
        /// Permit network access to configured provider process trees
        #[arg(long)]
        provider_network: bool,
        /// Direct device transport, defaults to a persistent loopback UDP port
        #[arg(long, conflicts_with = "offline")]
        peer_bind: Option<std::net::SocketAddr>,
        /// Unlock an existing profile without opening any peer transport
        #[arg(long)]
        offline: bool,
    },
    /// Connect using LIL_CODE_URL and LIL_CODE_TOKEN
    Api {
        #[command(subcommand)]
        command: Api,
    },
}
#[derive(Subcommand)]
enum Api {
    List {
        #[arg(long)]
        json: bool,
    },
    Describe {
        method: String,
        #[arg(long)]
        json: bool,
    },
    Call {
        method: String,
        #[arg(default_value = "{}")]
        params: String,
    },
    /// Stream refresh notifications as server-sent events
    Events,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Private files by default, including any SQLite sidecars.
    // SAFETY: process-wide mask only narrows permissions.
    unsafe {
        libc::umask(0o077);
    }
    match Cli::parse().command {
        Command::Serve {
            profile,
            port,
            passphrase_stdin,
            print_token,
            codex,
            opencode,
            provider_network,
            peer_bind,
            offline,
        } => {
            let password = Zeroizing::new(if passphrase_stdin {
                let mut line = String::new();
                io::stdin().read_line(&mut line)?;
                while matches!(line.as_bytes().last(), Some(b'\n' | b'\r')) {
                    line.pop();
                }
                line
            } else {
                rpassword::prompt_password("Profile passphrase: ")?
            });
            let (router, token, control) = lil_code::open(
                &profile,
                &password,
                lil_code::Providers {
                    codex,
                    opencode,
                    network: provider_network,
                },
                peer_bind,
                offline,
            )
            .await?;
            drop(password);
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
            let url = format!("http://{}", listener.local_addr()?);
            if print_token {
                println!("{}", json!({"url":url,"token":token}));
            } else {
                ensure!(
                    io::stderr().is_terminal(),
                    "Use --print-token with a private pipe for non-interactive startup"
                );
                eprintln!("Lil Code at {url}\nSession token (private): {token}");
            }
            io::stdout().flush()?;
            let mut terminate =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
            axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    tokio::select! {
                        _=tokio::signal::ctrl_c()=>{},
                        _=terminate.recv()=>{}
                    }
                    control.shutdown().await;
                })
                .await?;
        }
        Command::Api { command } => client(command).await?,
    }
    Ok(())
}
async fn client(cmd: Api) -> Result<()> {
    let url =
        std::env::var("LIL_CODE_URL").context("Set LIL_CODE_URL to the running server's URL")?;
    let address: std::net::SocketAddr = url
        .trim_end_matches('/')
        .strip_prefix("http://")
        .context("Expected a local HTTP URL")?
        .parse()?;
    ensure!(address.ip().is_loopback(), "Use a loopback address");
    let token = Zeroizing::new(std::env::var("LIL_CODE_TOKEN").context("Set LIL_CODE_TOKEN")?);
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .build()?;
    let (method, params, pretty) = match cmd {
        Api::Events => {
            let mut r = http
                .get(format!("http://{address}/v1/events"))
                .bearer_auth(&*token)
                .send()
                .await?
                .error_for_status()?;
            while let Some(chunk) = r.chunk().await? {
                io::stdout().write_all(&chunk)?;
                io::stdout().flush()?;
            }
            return Ok(());
        }
        Api::List { json } => ("api.list".to_owned(), json!({}), !json),
        Api::Describe { method, json } => {
            ("api.describe".to_owned(), json!({"method":method}), !json)
        }
        Api::Call { method, mut params } => {
            if method == "device.join" && params != "-" {
                bail!("Read the private invitation from stdin with api call device.join -")
            }
            if method == "account.save"
                && params != "-"
                && serde_json::from_str::<Value>(&params)
                    .is_ok_and(|v| v.get("credential").is_some())
            {
                bail!("Read credentials from private stdin with api call account.save -")
            }
            if params == "-" {
                params.clear();
                io::stdin().take(1048577).read_to_string(&mut params)?;
                ensure!(params.len() <= 1048576, "Input exceeds 1 MiB");
            }
            (method, serde_json::from_str(&params)?, false)
        }
    };
    ensure!(
        method
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || v == b'.'),
        "Invalid method name"
    );
    let response = http
        .post(format!("http://{address}/v1/{method}"))
        .bearer_auth(&*token)
        .timeout(Duration::from_secs(60))
        .json(&params)
        .send()
        .await?;
    let status = response.status();
    let result: Value = response.json().await?;
    if !status.is_success() {
        bail!("HTTP {status} {}", result["error"])
    }
    if pretty && method == "api.list" {
        let catalog: lil_code_protocol::Catalog = serde_json::from_value(result)?;
        for m in catalog.methods {
            println!("{:<24} {}", m.name, m.summary)
        }
    } else if pretty {
        println!("{}", serde_json::to_string_pretty(&result)?)
    } else {
        println!("{result}")
    }
    Ok(())
}
