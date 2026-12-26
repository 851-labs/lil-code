//! A loopback-only client for the [Miso v1 API](https://code.lil.tech/protocol).
//!
//! The caller supplies a session token. The client never reads environment
//! variables, follows redirects, uses proxies or retries a command. Reuse the
//! same request ID and input if a command's outcome is unknown. Keep the
//! original JSON for retries across clients. Omitting a field differs from
//! sending it with a null or default value.
//!
//! ```no_run
//! use miso_client::{Client, Result};
//! use miso_protocol::{Receipt, StartTurn, methods::TURN_START};
//!
//! async fn follow_up(
//!     client: &Client,
//!     request_id: String,
//!     thread_id: String,
//!     prompt: String,
//! ) -> Result<Receipt> {
//!     let input = StartTurn {
//!         request_id, thread_id, prompt, access: None, expected_head_turn_id: None,
//!         attachment_ids: vec![],
//!     };
//!     client.request(TURN_START, &input).await
//! }
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod discovery;
mod error;
mod events;
mod response;

pub use discovery::Discovery;
pub use error::{Error, Result};
pub use events::{ChangeBatch, Changes, Event, EventBytes, Events};
pub use miso_protocol::Change;

use miso_protocol::{
    Failure, HTTP_VERSION,
    methods::{Method, SERVER_HELLO},
};
use reqwest::{RequestBuilder, Response, redirect::Policy};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{net::SocketAddr, time::Duration};
use zeroize::Zeroizing;

/// An authenticated session with exactly one local server.
pub struct Client {
    address: SocketAddr,
    token: Zeroizing<String>,
    http: reqwest::Client,
    timeout: Duration,
    max_response: usize,
}

impl Client {
    /// Connect to a numeric loopback URL such as `http://127.0.0.1:1234`.
    /// Construction validates the destination without sending a request.
    pub fn new(url: &str, token: String) -> Result<Self> {
        let token = Zeroizing::new(token);
        let address = url
            .trim_end_matches('/')
            .strip_prefix("http://")
            .and_then(|address| address.parse::<SocketAddr>().ok())
            .filter(|address| address.ip().is_loopback() && address.port() != 0)
            .ok_or(Error::InvalidEndpoint)?;
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(Error::InvalidToken);
        }
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(3))
            .build()?;
        Ok(Self {
            address,
            token,
            http,
            timeout: Duration::from_secs(60),
            max_response: 64 * 1024 * 1024,
        })
    }

    /// Set the deadline and maximum response bytes for each JSON call.
    /// Defaults to 60 seconds and 64 MiB. Event streams have a separate lifetime.
    pub fn with_limits(mut self, timeout: Duration, max_bytes: usize) -> Self {
        self.timeout = timeout;
        self.max_response = max_bytes;
        self
    }

    /// Check an opaque ID before placing it in a copyable terminal command.
    /// Reject shell metacharacters, control bytes and reflected credentials.
    pub fn is_displayable_id(&self, id: &str) -> bool {
        id.len() <= 128
            && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && !id.contains(self.token.as_str())
    }

    /// Send a typed request. The client skips extra fields on response
    /// structs. Tagged enum payloads such as `newWorktree` retain their own
    /// validation. Unknown enum states and missing required fields return
    /// [`Error::InvalidResponse`]. Choose [`Self::request_json`] up front to
    /// preserve unfamiliar data without repeating a mutation.
    ///
    /// Check [`SERVER_HELLO`] before enabling commands. A different API major
    /// returns [`Error::UnsupportedVersion`]. There is no implicit handshake.
    pub async fn request<I, O>(&self, method: Method<I, O>, input: &I) -> Result<O>
    where
        I: Serialize,
        O: DeserializeOwned,
    {
        let (status, bytes) = self.send(method.name(), input).await?;
        if method.name() == SERVER_HELLO.name() {
            #[derive(Deserialize)]
            struct Version {
                version: u64,
            }
            let Version { version } =
                response::decode(&bytes).map_err(|_| Error::InvalidResponse(status))?;
            if version != u64::from(HTTP_VERSION) {
                return Err(Error::UnsupportedVersion(version));
            }
        }
        response::decode(&bytes).map_err(|_| Error::InvalidResponse(status))
    }

    /// Send a typed request and keep the complete response as JSON, including
    /// any fields added by a newer server. Useful for discovery and proxies.
    /// A raw hello preserves the reported version for the caller to check.
    pub async fn request_json<I: Serialize, O>(
        &self,
        method: Method<I, O>,
        input: &I,
    ) -> Result<Value> {
        self.json(method.name(), input).await
    }

    /// Invoke a method discovered at runtime using JSON.
    pub async fn call(&self, method: &str, input: &Value) -> Result<Value> {
        self.json(method, input).await
    }

    async fn json<I: Serialize>(&self, method: &str, input: &I) -> Result<Value> {
        let (status, bytes) = self.send(method, input).await?;
        serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse(status))
    }

    fn endpoint(&self, verb: reqwest::Method, name: &str) -> RequestBuilder {
        self.http
            .request(verb, format!("http://{}/v1/{name}", self.address))
            .bearer_auth(self.token.as_str())
    }

    async fn send<I: Serialize>(
        &self,
        method: &str,
        input: &I,
    ) -> Result<(u16, Zeroizing<Vec<u8>>)> {
        if !method
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return Err(Error::InvalidMethod);
        }
        let response = self
            .endpoint(reqwest::Method::POST, method)
            .timeout(self.timeout)
            .json(input)
            .send()
            .await?;
        let status = response.status();
        let limit = if status.is_success() {
            self.max_response
        } else {
            self.max_response.min(8192)
        };
        let bytes = body(response, limit).await?;
        if !status.is_success() {
            return Err(self.rejection(status.as_u16(), &bytes));
        }
        Ok((status.as_u16(), bytes))
    }

    // Never put an arbitrary HTTP error page, redirected location or echoed
    // session token into diagnostics. Only render the v1 error envelope.
    fn rejection(&self, status: u16, body: &[u8]) -> Error {
        let Ok(Failure { error }) = response::decode(body) else {
            return Error::InvalidResponse(status);
        };
        if !self.is_displayable_id(&error.code)
            || error.message.chars().any(char::is_control)
            || error.message.contains(self.token.as_str())
        {
            return Error::InvalidResponse(status);
        }
        Error::Rejected {
            status,
            code: error.code,
            message: error.message,
        }
    }
}

async fn body(mut response: Response, limit: usize) -> Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > limit - bytes.len() {
            return Err(Error::ResponseTooLarge(limit));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
