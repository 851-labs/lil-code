//! The loopback HTTP interface to Lil Code. Serve the returned router
//! on a local listener and keep the owner token private.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod http;

pub use lil_code_runtime::{ApiReference, Control, Providers, api_reference};
use std::{net::SocketAddr, path::Path};

/// Unlock a profile and return its HTTP router, owner token and shutdown handle.
/// Only authenticated peer traffic uses the optional device address. Offline
/// mode requires an initialized device and leaves provider policy unchanged.
pub async fn open(
    profile: &Path,
    passphrase: &str,
    providers: Providers,
    peer_bind: Option<SocketAddr>,
    offline: bool,
) -> anyhow::Result<(axum::Router, String, Control)> {
    let (runtime, token, control) =
        lil_code_runtime::open(profile, passphrase, providers, peer_bind, offline).await?;
    Ok((http::router(runtime), token, control))
}
