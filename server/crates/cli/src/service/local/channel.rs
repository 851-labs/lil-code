//! Bounded, private frames for the inherited launch pipe and per-profile socket.
//! The public HTTP API never sees a control key or accepts a stop request.

use super::MAX_INPUT;
use crate::serve::Launch;
use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use lil_code_protocol::HTTP_VERSION;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::net::{Ipv4Addr, SocketAddrV4};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bootstrap {
    pub credentials: Credentials,
    pub launch: Launch,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Credentials {
    pub control_key: Zeroizing<String>,
    pub passphrase: Option<Zeroizing<String>>,
}

impl Credentials {
    pub(super) fn read() -> Result<Self> {
        let credentials: Self = super::private_input()?;
        credentials.validate()?;
        Ok(credentials)
    }

    pub(super) fn validate(&self) -> Result<()> {
        let mut key = Zeroizing::new([0u8; 32]);
        ensure!(
            self.control_key.len() == 43
                && URL_SAFE_NO_PAD
                    .decode_slice(self.control_key.as_bytes(), key.as_mut())
                    .is_ok_and(|n| n == 32),
            "Expected a private 32-byte controlKey in unpadded base64url"
        );
        if let Some(password) = &self.passphrase {
            ensure!(
                password != &self.control_key,
                "Use separate profile and control credentials"
            );
            ensure!(
                (12..=4096).contains(&password.len()) && !password.contains(['\n', '\r', '\0']),
                "Use a single passphrase of 12 to 4096 bytes"
            );
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Greeting {
    pub instance_id: String,
    pub device_id: String,
    pub url: String,
    pub version: u8,
}

impl Greeting {
    pub(super) async fn receive(stream: &mut UnixStream) -> Result<Self> {
        let greeting: Self = receive(stream)
            .await
            .context("Service unavailable. Discover again before retrying")?;
        ensure!(
            greeting.version == HTTP_VERSION,
            "Incompatible service version"
        );
        let addr = greeting
            .url
            .strip_prefix("http://")
            .and_then(|s| s.parse::<SocketAddrV4>().ok());
        ensure!(
            addr.is_some_and(|a| *a.ip() == Ipv4Addr::LOCALHOST && a.port() != 0)
                && Uuid::try_parse(&greeting.instance_id)
                    .is_ok_and(|x| x.to_string() == greeting.instance_id)
                && greeting.device_id.len() == 64
                && greeting.device_id.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid managed service identity"
        );
        Ok(greeting)
    }
}

#[derive(Deserialize, Serialize)]
pub(super) enum Action {
    Attach,
    AttachWith(Launch),
    Api,
    Stop,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub instance_id: String,
    pub control_key: Zeroizing<String>,
    pub action: Action,
}

#[derive(Deserialize, Serialize)]
pub(super) enum Reply {
    Attached,
    DifferentOptions,
    Session(Zeroizing<String>),
    Denied,
    Busy,
    Stopped,
}

pub(super) async fn send(stream: &mut UnixStream, value: &impl Serialize) -> Result<()> {
    let bytes = Zeroizing::new(serde_json::to_vec(value)?);
    ensure!(bytes.len() <= MAX_INPUT, "Oversized service frame");
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    Ok(())
}

pub(super) async fn receive<T: DeserializeOwned>(stream: &mut UnixStream) -> Result<T> {
    let len = stream.read_u32().await? as usize;
    ensure!(len <= MAX_INPUT, "Oversized service frame");
    let mut body = Zeroizing::new(vec![0u8; len]);
    stream.read_exact(&mut body).await?;
    serde_json::from_slice(&body).map_err(|_| anyhow!("Invalid service frame"))
}
