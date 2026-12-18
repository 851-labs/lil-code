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

mod service;
mod terminal_cli;

#[derive(Parser)]
#[command(
    version,
    about = "Local Lil Code server and public API client",
    after_help = "A local Codex or Claude sign-in supports chat and attachments in an empty folder.
To let a model read files, edit your project or run tests, use Codex or OpenCode
with an API key. File, Git and terminal commands use Lil Code permissions.

https://code.lil.tech/accounts"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Manage the per-user Linux systemd service
    Service {
        #[command(subcommand)]
        command: service::Action,
    },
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
        /// Trusted Claude Code on macOS for chat with your local sign-in
        #[arg(long)]
        claude: Option<PathBuf>,
        /// Trusted Codex executable. Use a local sign-in for chat or an API key for project access
        #[arg(long)]
        codex: Option<PathBuf>,
        /// Trusted OpenCode executable for an account with an OpenAI API key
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
        peer_bind: Option<std::net::SocketAddr>,
        /// Unlock an existing profile without opening any peer transport
        #[arg(long)]
        offline: bool,
    },
    /// Interact with a host shell. Press Ctrl-] to detach.
    Terminal {
        #[command(subcommand)]
        command: crate::terminal_cli::TerminalCommand,
    },
    /// Pair a full device using the current server's owner token
    Pair {
        #[command(subcommand)]
        command: Pair,
    },
    /// Inspect the local API or connect using LIL_CODE_URL and LIL_CODE_TOKEN
    Api {
        #[command(subcommand)]
        command: ApiCommand,
    },
}
#[derive(Subcommand)]
enum Pair {
    /// Print a private QR and code. The invitation expires in five minutes.
    Invite {
        /// Write only the secret code to a private pipe
        #[arg(long)]
        code_only: bool,
    },
    /// Trust every member with all supported accounts and shared data
    Join {
        /// Read the private code from a pipe instead of a hidden prompt
        #[arg(long)]
        code_stdin: bool,
    },
}

#[derive(Subcommand)]
enum ApiCommand {
    /// Write the complete JSON reference without a server or credentials
    Export,
    #[command(flatten)]
    Online(Api),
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
    /// Invoke a method with JSON or read the JSON from private stdin with '-'
    Call {
        method: String,
        /// JSON object. Credentials, pairing codes and terminal input require '-' and private stdin.
        #[arg(default_value = "{}")]
        params: String,
    },
    /// Stream refresh notifications as server-sent events
    Events,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Private files by default, including any SQLite sidecars.
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    match Cli::parse().command {
        Command::Service { command } => service::execute(command).await?,
        Command::Serve {
            profile,
            port,
            passphrase_stdin,
            print_token,
            claude,
            codex,
            opencode,
            gh,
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
                    claude,
                    codex,
                    opencode,
                    gh,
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
        Command::Terminal { command } => Client::connect()?.terminal(command, "lil-code").await?,
        Command::Api { command } => match command {
            ApiCommand::Export => {
                let mut out = io::stdout().lock();
                serde_json::to_writer_pretty(&mut out, &lil_code::api_reference())?;
                writeln!(out)?;
            }
            ApiCommand::Online(cmd) => Client::connect()?.api(cmd).await?,
        },
        Command::Pair { command } => Client::connect()?.pair(command).await?,
    }
    Ok(())
}
struct Client {
    address: std::net::SocketAddr,
    token: Zeroizing<String>,
    http: reqwest::Client,
}
impl Client {
    fn connect() -> Result<Self> {
        let url = std::env::var("LIL_CODE_URL")
            .context("Set LIL_CODE_URL to the running server's URL")?;
        let token = Zeroizing::new(std::env::var("LIL_CODE_TOKEN").context("Set LIL_CODE_TOKEN")?);
        Self::local(&url, token)
    }

    fn local(url: &str, token: Zeroizing<String>) -> Result<Self> {
        let address: std::net::SocketAddr = url
            .trim_end_matches('/')
            .strip_prefix("http://")
            .context("Expected a local HTTP URL")?
            .parse()?;
        ensure!(address.ip().is_loopback(), "Use a loopback address");
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .build()?;
        Ok(Self {
            address,
            token,
            http,
        })
    }

    async fn pair(&self, cmd: Pair) -> Result<()> {
        let id = uuid::Uuid::new_v4();
        match cmd {
            Pair::Invite { code_only } => {
                ensure!(
                    code_only || io::stdout().is_terminal(),
                    "Use --code-only with a private pipe"
                );
                let result = self
                    .call("device.invite", &json!({"requestId":id.to_string()}))
                    .await?;
                let invite: lil_code_protocol::Invitation = serde_json::from_value(result)?;
                if !code_only {
                    use qrcode::render::unicode::Dense1x2;
                    let qr = qrcode::QrCode::new(invite.code.as_bytes())?
                        .render::<Dense1x2>()
                        .build();
                    eprintln!(
                        "Keep this private. Pairing shares all accounts with the new device."
                    );
                    // Force black on white on both light and dark terminals.
                    for line in qr.lines() {
                        println!("\x1b[30;107m{line}\x1b[0m")
                    }
                    eprintln!("Scan or enter the code on the joining device within five minutes.");
                }
                println!("{}", invite.code);
            }
            Pair::Join { code_stdin } => {
                let code = Zeroizing::new(if code_stdin {
                    let mut s = String::new();
                    io::stdin().take(258).read_to_string(&mut s)?;
                    ensure!(s.len() <= 257, "Invitation is too long");
                    s
                } else {
                    eprintln!("Joining shares all supported accounts and history with the group.");
                    rpassword::prompt_password("Private invitation code: ")?
                });
                let result = self
                    .call(
                        "device.join",
                        &json!({"requestId":id.to_string(),"code":code.trim()}),
                    )
                    .await?;
                println!("{result}");
            }
        }
        Ok(())
    }

    async fn api(&self, cmd: Api) -> Result<()> {
        let (method, params, pretty) = match cmd {
            Api::Events => {
                let mut r = self
                    .http
                    .get(format!("http://{}/v1/events", self.address))
                    .bearer_auth(&*self.token)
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
                if method == "terminal.input" && params != "-" {
                    bail!("Read private terminal input with api call terminal.input -")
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
        let result = self.call(&method, &params).await?;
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

    async fn call(&self, method: &str, params: &Value) -> Result<Value> {
        ensure!(
            method
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || v == b'.'),
            "Invalid method name"
        );
        let response = self
            .http
            .post(format!("http://{}/v1/{method}", self.address))
            .bearer_auth(&*self.token)
            .timeout(Duration::from_secs(60))
            .json(params)
            .send()
            .await?;
        let status = response.status();
        let result: Value = response.json().await?;
        if !status.is_success() {
            bail!("HTTP {status} {}", result["error"])
        }

        Ok(result)
    }
}
