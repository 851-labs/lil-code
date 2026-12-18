//! The per-user Lil Code server. Embedders call [`open`] once per profile.
//!
//! All API clients use the same authenticated HTTP router. Server state,
//! execution, device membership and durable receipts share a profile lifetime.

#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod accounts;
mod api;
mod attachments;
mod checkout;
mod db;
mod delegation;
mod devices;
mod error;
mod extensions;
mod files;
mod git;
mod history;
mod http;
mod imports;
mod inspect;
mod interaction;
mod maintenance;
mod mcp;
mod protection;
mod pulls;
mod queue;
mod remote;
mod replica;
mod restore;
mod tasks;
mod terminal;
mod threads;
mod vcs;
mod worker;

pub use api::{ApiReference, api_reference};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use db::Db;
use error::{Error, Result};
use lil_code_sandbox as sandbox;
use lil_code_transport as transport;
use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
pub use worker::Providers;

fn token() -> String {
    B64.encode(rand::random::<[u8; 32]>())
}
fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Clone)]
enum Change {
    Access,
    Refresh,
    Project(String),
}
struct App {
    db: Mutex<Db>,
    net: Option<transport::Transport>,
    shutdown: CancellationToken,
    pairing: Mutex<()>,
    dispatches: std::sync::RwLock<()>,
    terminals: terminal::Registry,
    mcp_slots: tokio::sync::Semaphore,
    providers: Providers,
    running: Mutex<std::collections::HashMap<String, tokio_util::sync::CancellationToken>>,
    owner: [u8; 32],
    bus: broadcast::Sender<Change>,
}
impl App {
    fn lock(&self) -> Result<MutexGuard<'_, Db>> {
        self.db.lock().map_err(|_| Error::internal())
    }
    fn notify(&self, event: Change) {
        let _ = self.bus.send(event);
    }
}
/// Lifecycle control retained by the process hosting the HTTP router.
pub struct Control(std::sync::Weak<App>);
impl Control {
    /// Stop new mutations, wake open streams, cancel work, then allow bounded
    /// checkout review and final status writes before closing the profile.
    pub async fn shutdown(self) {
        let Some(app) = self.0.upgrade() else { return };
        app.shutdown.cancel();
        let closing = app.clone();
        let terminals = tokio::task::spawn_blocking(move || closing.terminals.shutdown());
        if let Ok(running) = app.running.lock() {
            for cancel in running.values() {
                cancel.cancel()
            }
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(35), async {
            let _ = terminals.await;
            while app.running.lock().is_ok_and(|jobs| !jobs.is_empty()) {
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            }
        })
        .await;
    }
}

/// Unlock a private profile and construct its HTTP router, owner token and
/// shutdown handle. Serve the router on loopback. The optional device address
/// is for authenticated peer connections only.
///
/// Offline mode requires an initialized device. It still permits local API
/// operations and does not change provider network policy.
pub async fn open(
    profile: &Path,
    passphrase: &str,
    providers: Providers,
    peer_bind: Option<std::net::SocketAddr>,
    offline: bool,
) -> anyhow::Result<(axum::Router, String, Control)> {
    let db = Db::open(profile, passphrase)?;
    threads::recover(&db).map_err(|_| anyhow::anyhow!("Profile recovery failed"))?;
    let address = devices::address(&db, peer_bind)
        .map_err(|_| anyhow::anyhow!("Cannot load device address"))?;
    let net = if offline {
        anyhow::ensure!(
            address.port() != 0,
            "Initialize this profile once before using --offline"
        );
        devices::init(&db, address).map_err(|e| anyhow::anyhow!("{}", e.2))?;
        None
    } else {
        let net = transport::Transport::bind(db.key.clone(), address)
            .await
            .map_err(|e| anyhow::anyhow!(
                "Could not bind direct peer address ({e}). Use --offline to unlock an existing profile without sync."
            ))?;
        devices::init(&db, net.address()).map_err(|e| anyhow::anyhow!("{}", e.2))?;
        Some(net)
    };
    let schedule =
        tasks::enabled(&db).map_err(|_| anyhow::anyhow!("Cannot read local task settings"))?;
    let secret = token();
    let app = Arc::new(App {
        providers,
        net,
        shutdown: CancellationToken::new(),
        pairing: Mutex::default(),
        dispatches: Default::default(),
        terminals: terminal::Registry::default(),
        mcp_slots: tokio::sync::Semaphore::new(4),
        running: Mutex::default(),
        db: Mutex::new(db),
        owner: *blake3::hash(secret.as_bytes()).as_bytes(),
        bus: broadcast::channel(128).0,
    });
    app.start_network();
    if let Some(generation) = schedule {
        app.start_scheduler(generation);
    }
    let control = Control(Arc::downgrade(&app));
    let lifetime = Arc::new(app.shutdown.clone().drop_guard());
    Ok((
        http::router(app).layer(axum::Extension(lifetime)),
        secret,
        control,
    ))
}
