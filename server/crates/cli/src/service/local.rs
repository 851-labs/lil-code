//! Lifecycle commands accept private input through a pipe. A caller with
//! an HTTP token may check a running server but cannot manage its process.

use anyhow::{Context, Result, anyhow, ensure};
use clap::Args;
use lil_code_client::{Client, Error};
use lil_code_protocol::{
    Hello,
    methods::{THREAD_LIST, THREAD_READ},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use std::{
    io::{self, BufRead, IsTerminal, Read},
    time::Duration,
};
use tokio::time::timeout;
use zeroize::Zeroizing;

const PROBE_LIMIT: Duration = Duration::from_secs(3);
const MAX_INPUT: usize = 16 * 1024;

#[derive(Args)]
#[group(required = true, multiple = false)]
pub(crate) struct Location {
    /// Check a known server. Pipe one private JSON line with url, token and deviceId
    #[arg(long)]
    external: bool,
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
    // Older foreground servers have no management socket. The caller must
    // already trust this endpoint and know the expected device identity.
    pub(super) async fn external(self) -> Result<()> {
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
    Ok(server.hello)
}
