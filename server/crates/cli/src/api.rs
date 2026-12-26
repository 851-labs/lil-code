//! API discovery, private input handling and presentation.

use anyhow::{Result, bail, ensure};
use clap::Subcommand;
use miso_client::Client;
use miso_protocol::{
    Describe, Empty,
    methods::{API_DESCRIBE, API_LIST},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, Write};
use zeroize::Zeroizing;

const MAX_INPUT: usize = 1024 * 1024;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Write the complete JSON reference without a server or credentials
    Export,
    /// Write the OpenAPI 3.1 contract as JSON without connecting to a server
    #[command(name = "openapi")]
    OpenApi,
    #[command(flatten)]
    Online(Api),
}

#[derive(Subcommand)]
pub(crate) enum Api {
    /// List methods and summaries
    List {
        #[arg(long)]
        json: bool,
    },
    /// Inspect one request, response and example
    Describe {
        method: String,
        #[arg(long)]
        json: bool,
    },
    /// Invoke a method with JSON or read stdin with '-'
    Call {
        method: String,
        /// JSON object. Use '-' for credentials, pairing codes and terminal input.
        /// Pipe private JSON or enter one hidden line at the prompt.
        #[arg(default_value = "{}")]
        params: String,
    },
    /// Stream changes or refresh notifications as server-sent events
    Events {
        /// Stream new message text in place of refresh hints for that text
        #[arg(long)]
        text: bool,
        /// Follow changes after a workspace.read or thread.read cursor
        #[arg(long, value_name = "CURSOR", conflicts_with = "text")]
        after: Option<String>,
    },
}

pub(crate) fn export() -> Result<()> {
    print_json(&miso::api_reference(), true)
}

pub(crate) fn openapi() -> Result<()> {
    print_json(&miso_server::openapi()?, true)
}

fn print_json(value: &impl Serialize, pretty: bool) -> Result<()> {
    let mut out = io::stdout().lock();
    if pretty {
        serde_json::to_writer_pretty(&mut out, value)?;
    } else {
        serde_json::to_writer(&mut out, value)?;
    }
    writeln!(out)?;
    Ok(())
}

/// Plain text uses only the display fields. JSON output preserves everything
/// the connected server advertised, even on a newer version.
#[derive(Deserialize)]
struct Catalog {
    methods: Vec<Summary>,
}

#[derive(Deserialize)]
struct Summary {
    name: String,
    summary: String,
}

impl Api {
    pub(crate) async fn execute(self, client: Client) -> Result<()> {
        match self {
            Self::List { json } => {
                let catalog = client.request_json(API_LIST, &Empty {}).await?;
                if json {
                    return print_json(&catalog, false);
                }
                let catalog: Catalog = serde_json::from_value(catalog)?;
                let mut out = io::stdout().lock();
                for method in catalog.methods {
                    writeln!(out, "{:<24} {}", method.name, method.summary)?;
                }
                Ok(())
            }
            Self::Describe { method, json } => {
                let result = client
                    .request_json(API_DESCRIBE, &Describe { method })
                    .await?;
                print_json(&result, !json)
            }
            Self::Call { method, params } => {
                let input = parse_input(&method, params)?;
                let result = client.call(&method, &input).await?;
                print_json(&result, false)
            }
            Self::Events { text, after } => {
                let mut stream = match after {
                    Some(cursor) => client.change_bytes(&cursor).await?,
                    None => client.event_bytes(text).await?,
                };
                while let Some(chunk) = stream.next_chunk().await? {
                    let mut out = io::stdout().lock();
                    out.write_all(&chunk)?;
                    out.flush()?;
                }
                Ok(())
            }
        }
    }
}

fn parse_input(method: &str, params: String) -> Result<Value> {
    let raw = Zeroizing::new(params);
    if *raw == "-" {
        let private = matches!(method, "device.join" | "terminal.input" | "account.save");
        let raw = crate::input::read(MAX_INPUT, private.then_some("Private JSON (one line): "))?;
        ensure!(raw.len() <= MAX_INPUT, "Input exceeds 1 MiB");
        return Ok(serde_json::from_str(&raw)?);
    }
    if matches!(method, "device.join" | "terminal.input") {
        bail!("Read private input from stdin with api call {method} -");
    }
    let input: Value = serde_json::from_str(&raw)?;
    if method == "account.save" && input.get("credential").is_some() {
        bail!("Read credentials from private stdin with api call account.save -");
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_values_never_belong_in_command_line_arguments() {
        for method in ["device.join", "account.save", "terminal.input"] {
            let error =
                parse_input(method, r#"{"credential":"synthetic-marker"}"#.into()).unwrap_err();
            assert!(!error.to_string().contains("synthetic-marker"));
            assert!(error.to_string().contains("stdin"));
        }
        assert!(parse_input("account.save", r#"{"name":"Work"}"#.into()).is_ok());
    }
}
