//! Open a profile with [`open`] and serve it with [`Loopback`].
//! Keep the owner token private.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod http;
mod openapi;

pub use lil_code_runtime::{ApiReference, Control, Providers, api_reference};
pub use openapi::openapi;
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
};
use tokio::net::TcpListener;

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

/// A local API bound to IPv4 loopback. The CLI can publish readiness after
/// binding and before serving. A paired device uses a separate transport.
pub struct Loopback {
    listener: TcpListener,
    address: SocketAddr,
    router: axum::Router,
}

impl Loopback {
    /// Bind the router from [`open`]. Port zero selects an available port.
    pub async fn bind(router: axum::Router, port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let address = listener.local_addr()?;
        Ok(Self {
            listener,
            address,
            router,
        })
    }

    /// The actual address selected by the OS.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Serve until the caller requests a graceful shutdown. Arrange for
    /// [`Control::shutdown`] to close event streams before draining connections.
    pub async fn serve(
        self,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        axum::serve(self.listener, self.router)
            .with_graceful_shutdown(shutdown)
            .await
    }
}
