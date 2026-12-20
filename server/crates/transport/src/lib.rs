//! Direct device transport. Each QUIC connection carries one bounded exchange.
//! Iroh authenticates both device keys. The application must still check current
//! membership (or a one-time invitation) before acting on a request.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint, EndpointAddr, PublicKey, RelayMode, SecretKey,
    endpoint::{
        BindOpts, Incoming, IncomingAddr, NetReportConfig, PortmapperConfig, QuicTransportConfig,
        RecvStream, SendStream, presets,
    },
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    task::{JoinSet, spawn_blocking},
    time::timeout,
};

// Version 2 carries explicit account authentication and per-turn access.
// An older peer must never reinterpret a file permission or billing choice.
const ALPN: &[u8] = b"lil-code/device/2";
const MAX_FRAME: usize = 10 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 8;
const HANDSHAKE: Duration = Duration::from_secs(5);
const EXCHANGE: Duration = Duration::from_secs(30);

/// A direct QUIC endpoint with bounded, independently limited inbound and
/// outbound exchanges. Clones share the socket and concurrency limits.
#[derive(Clone)]
pub struct Transport {
    endpoint: Endpoint,
    local: SocketAddr,
    inbound: Arc<Semaphore>,
    outbound: Arc<Semaphore>,
}

fn unicast(addr: SocketAddr) -> bool {
    let SocketAddr::V4(v4) = addr else {
        return false;
    };
    !v4.ip().is_unspecified() && !v4.ip().is_broadcast() && !v4.ip().is_multicast()
}

impl Transport {
    /// The caller defaults to 127.0.0.1:0. Only an explicit interface IP opts
    /// into non-loopback traffic. Never open a wildcard or implicit IPv6 socket.
    pub async fn bind(key: SecretKey, address: SocketAddr) -> Result<Self> {
        ensure!(unicast(address), "Specify a single local IPv4 address");
        // On a fast restart the old QUIC endpoint can still be draining.
        // Retry only a transient port conflict, never change the signed address.
        let mut delays = [20, 40, 80, 160, 320].into_iter();
        loop {
            match Self::bind_once(key.clone(), address).await {
                Err(e)
                    if address.port() != 0
                        && matches!(
                            e.downcast_ref::<iroh::endpoint::BindError>(),
                            Some(iroh::endpoint::BindError::Sockets {source, ..})
                                if source.kind() == std::io::ErrorKind::AddrInUse
                        ) =>
                {
                    let Some(ms) = delays.next() else {
                        return Err(e);
                    };
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                }
                result => return result,
            }
        }
    }

    async fn bind_once(key: SecretKey, address: SocketAddr) -> Result<Self> {
        // Limit iroh's own path selection as well as explicit application dials.
        let mut route = BindOpts::default();
        if address.ip().is_loopback() {
            route = route.set_prefix_len(8).set_is_default_route(false);
        }
        let config = QuicTransportConfig::builder()
            .max_concurrent_bidi_streams(1u32.into())
            .max_concurrent_uni_streams(0u32.into())
            .datagram_receive_buffer_size(None)
            .receive_window(1_048_576u32.into())
            .stream_receive_window(1_048_576u32.into())
            .send_window(1_048_576)
            .build();
        let endpoint = Endpoint::builder(presets::Minimal)
            .secret_key(key)
            .alpns(vec![ALPN.to_vec()])
            .transport_config(config)
            .relay_mode(RelayMode::Disabled)
            .clear_address_lookup()
            .portmapper_config(PortmapperConfig::Disabled)
            .net_report_config(NetReportConfig::minimal())
            .clear_ip_transports()
            .bind_addr_with_opts(address, route)?
            .bind()
            .await?;
        let addresses = endpoint.bound_sockets();
        ensure!(
            addresses.len() == 1
                && addresses[0].ip() == address.ip()
                && (address.port() == 0 || addresses[0].port() == address.port()),
            "Unexpected peer bind address"
        );
        Ok(Self {
            endpoint,
            local: addresses[0],
            inbound: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            outbound: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
        })
    }

    /// The concrete address to advertise in the signed group roster.
    pub fn address(&self) -> SocketAddr {
        self.local
    }

    fn accepts(&self, address: SocketAddr) -> bool {
        unicast(address)
            && address.port() != 0
            && (!self.local.ip().is_loopback() || address.ip().is_loopback())
    }

    /// Exchange one frame with the named device. A timeout leaves the result
    /// unknown. The application is responsible for deduplicating retries.
    pub async fn request(
        &self,
        peer: PublicKey,
        address: SocketAddr,
        request: Vec<u8>,
    ) -> Result<Vec<u8>> {
        ensure!(
            self.accepts(address),
            "Peer address outside configured transport"
        );
        ensure!(request.len() <= MAX_FRAME, "Request exceeds size limit");
        let _permit = self.outbound.try_acquire().context("Busy peer transport")?;
        let addr = EndpointAddr::new(peer).with_ip_addr(address);
        let conn = timeout(HANDSHAKE, self.endpoint.connect(addr, ALPN)).await??;
        ensure!(conn.remote_id() == peer, "Peer identity mismatch");
        let response = timeout(EXCHANGE, async {
            let (mut send, mut recv) = conn.open_bi().await?;
            write_frame(&mut send, &request).await?;
            read_frame(&mut recv).await
        })
        .await;
        conn.close(0u32.into(), b"");
        response.context("Peer exchange timeout")?
    }

    /// Accept frames until the endpoint closes. The handler runs on the
    /// blocking pool and decides whether the authenticated peer may proceed.
    pub async fn serve(
        self,
        handler: impl Fn(PublicKey, Vec<u8>) -> Option<Vec<u8>> + Send + Sync + 'static,
    ) {
        let handler = Arc::new(handler);
        let mut tasks = JoinSet::new();
        while let Some(incoming) = self.endpoint.accept().await {
            while tasks.try_join_next().is_some() {}
            if !matches!(incoming.remote_addr(), IncomingAddr::Ip(addr) if self.accepts(addr)) {
                incoming.ignore();
                continue;
            }
            if !incoming.remote_addr_validated() {
                let _ = incoming.retry();
                continue;
            }
            let Ok(permit) = self.inbound.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let handler = handler.clone();
            tasks.spawn(async move {
                // A peer closing early, timing out or being denied is normal.
                let _ = timeout(EXCHANGE, answer(incoming, handler, permit)).await;
            });
        }
        tasks.shutdown().await;
    }

    /// Stop accepting new connections and drain the shared endpoint.
    pub async fn close(&self) {
        self.endpoint.close().await;
    }
}

// A dropped QUIC send stream can still reach the reader as a clean FIN.
// Require the entire declared length and FIN before handing anything to a
// caller, even when a partial payload would itself be syntactically valid.
async fn read_frame(recv: &mut RecvStream) -> Result<Vec<u8>> {
    let mut header = [0; 4];
    recv.read_exact(&mut header).await?;
    let len = u32::from_be_bytes(header) as usize;
    ensure!(len <= MAX_FRAME, "Oversized peer frame");
    let mut data = vec![0; len];
    recv.read_exact(&mut data).await?;
    ensure!(
        recv.read(&mut [0; 1]).await?.is_none(),
        "Trailing peer data"
    );
    Ok(data)
}

async fn write_frame(send: &mut SendStream, bytes: &[u8]) -> Result<()> {
    ensure!(bytes.len() <= MAX_FRAME, "Oversized peer frame");
    send.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    send.write_all(bytes).await?;
    send.finish()?;
    Ok(())
}

async fn answer(
    incoming: Incoming,
    handler: Arc<impl Fn(PublicKey, Vec<u8>) -> Option<Vec<u8>> + Send + Sync + 'static>,
    permit: OwnedSemaphorePermit,
) -> Result<()> {
    let conn = timeout(HANDSHAKE, incoming).await??;
    let peer = conn.remote_id();
    let (mut send, mut recv) = conn.accept_bi().await?;
    let input = read_frame(&mut recv).await?;
    // A timed-out blocking callback cannot be forcibly stopped. Keep its
    // permit until it actually returns so disconnected callers cannot pile up.
    let (output, _permit) = spawn_blocking(move || (handler(peer, input), permit)).await?;
    let Some(bytes) = output.filter(|b| b.len() <= MAX_FRAME) else {
        send.reset(1u32.into())?;
        conn.close(1u32.into(), b"");
        return Ok(());
    };
    write_frame(&mut send, &bytes).await?;
    // Closing immediately after finish can discard queued response packets.
    let _ = send.stopped().await;
    Ok(())
}

#[cfg(test)]
mod tests;
