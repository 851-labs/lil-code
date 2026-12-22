//! The runtime owns the profile lifetime. The embedder's control handle is
//! weak so keeping it after server exit cannot retain the profile lock.

mod maintenance;

use crate::{
    Providers, Runtime,
    db::Db,
    devices,
    error::{Error, Result},
    tasks, terminal, threads, token,
};
use lil_code_transport::Transport;
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, RwLock, Weak},
    time::Duration,
};
use tokio::sync::{Semaphore, broadcast};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) enum Change {
    Access,
    Refresh,
    Project(String),
    Thread {
        project: Option<String>,
        account: Option<String>,
    },
}

impl Change {
    /// Filter before publishing a refresh hint, including folderless work.
    pub(crate) fn thread(thread: &lil_code_protocol::Thread) -> Self {
        Self::Thread {
            project: thread.project_id.clone(),
            account: thread.account_id.clone(),
        }
    }
}

/// Shared state for exactly one open profile. A command holding the database
/// guard may only try to acquire the pairing and dispatch gates. Waiting for
/// either gate could deadlock a peer response that needs to reacquire the DB.
pub(crate) struct App {
    db: Mutex<Db>,
    pub(crate) net: Option<Transport>,
    pub(crate) shutdown: CancellationToken,
    pub(crate) pairing: Mutex<()>,
    pub(crate) logins: devices::remote::login::Registry,
    pub(crate) dispatches: RwLock<()>,
    pub(crate) terminals: terminal::Registry,
    pub(crate) mcp_slots: Semaphore,
    pub(crate) providers: Providers,
    pub(crate) sessions: lil_code_agents::Sessions,
    pub(crate) running: Mutex<HashMap<String, CancellationToken>>,
    pub(crate) owner: [u8; 32],
    pub(crate) bus: broadcast::Sender<Change>,
}

impl App {
    pub(crate) fn new(
        db: Db,
        providers: Providers,
        net: Option<Transport>,
        owner: [u8; 32],
    ) -> Arc<Self> {
        Arc::new(Self {
            db: Mutex::new(db),
            providers,
            sessions: Default::default(),
            net,
            owner,
            shutdown: CancellationToken::new(),
            pairing: Mutex::default(),
            logins: Default::default(),
            dispatches: RwLock::default(),
            terminals: terminal::Registry::default(),
            mcp_slots: Semaphore::new(4),
            running: Mutex::default(),
            bus: broadcast::channel(128).0,
        })
    }

    pub(crate) fn try_lock(&self) -> Result<Option<MutexGuard<'_, Db>>> {
        match self.db.try_lock() {
            Ok(db) => Ok(Some(db)),
            Err(std::sync::TryLockError::WouldBlock) => Ok(None),
            Err(std::sync::TryLockError::Poisoned(_)) => Err(Error::internal()),
        }
    }

    pub(crate) fn lock(&self) -> Result<MutexGuard<'_, Db>> {
        self.db.lock().map_err(|_| Error::internal())
    }

    /// A missed notification is harmless. Clients read a fresh snapshot on
    /// reconnect or after the event channel falls behind.
    pub(crate) fn notify(&self, event: Change) {
        if matches!(
            &event,
            Change::Access | Change::Refresh | Change::Project(_)
        ) {
            self.sessions.invalidate();
        }
        let _ = self.bus.send(event);
    }
}

/// Lifecycle control for a running profile.
pub struct Control {
    app: Weak<App>,
}

impl Control {
    #[cfg(test)]
    pub(crate) fn app(&self) -> Arc<App> {
        self.app
            .upgrade()
            .expect("test runtime must still be alive")
    }

    /// Stop new mutations, wake open streams, cancel work, then allow bounded
    /// checkout review and final status writes before closing the profile.
    pub async fn shutdown(self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.shutdown.cancel();
        app.sessions.close();
        let closing = Arc::clone(&app);
        let terminals = tokio::task::spawn_blocking(move || closing.terminals.shutdown());
        if let Ok(running) = app.running.lock() {
            for cancel in running.values() {
                cancel.cancel();
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(35), async {
            let _ = terminals.await;
            while app.logins.busy() || app.running.lock().is_ok_and(|jobs| !jobs.is_empty()) {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await;
    }
}

/// Unlock a private profile and return the runtime, owner token and control handle.
/// The optional device address is for authenticated peer connections only.
/// Keep the owner token private. Dropping the last runtime stops background work.
///
/// Offline mode requires an initialized device. It still permits local API
/// operations and does not change provider network policy.
pub async fn open(
    profile: &Path,
    passphrase: &str,
    providers: Providers,
    peer_bind: Option<SocketAddr>,
    offline: bool,
) -> anyhow::Result<(Runtime, String, Control)> {
    #[cfg(target_os = "linux")]
    anyhow::ensure!(
        !crate::sandbox::overlaps_claude_login(profile),
        "Keep the profile separate from the Claude Code login"
    );
    let db = Db::open(profile, passphrase)?;
    lil_code_agents::recover_codex_logins(db.profile())?;
    crate::worker::scratch::recover(db.profile())?;
    threads::recover(&db).map_err(|_| anyhow::anyhow!("Profile recovery failed"))?;
    let address = devices::address(&db, peer_bind)
        .map_err(|_| anyhow::anyhow!("Cannot load device address"))?;
    let net = if offline {
        anyhow::ensure!(
            address.port() != 0,
            "Initialize this profile once before using --offline"
        );
        devices::init(&db, address)?;
        None
    } else {
        let net = Transport::bind(db.transport_key(), address)
            .await
            .map_err(|error| {
                anyhow::anyhow!(
                    "Could not bind direct peer address ({error}). Use --offline to unlock an existing profile without sync."
                )
            })?;
        devices::init(&db, net.address())?;
        Some(net)
    };
    let schedule =
        tasks::enabled(&db).map_err(|_| anyhow::anyhow!("Cannot read local task settings"))?;
    let secret = token();
    let owner = *blake3::hash(secret.as_bytes()).as_bytes();
    let app = App::new(db, providers, net, owner);
    app.start_network();
    if let Some(generation) = schedule {
        app.start_scheduler(generation);
    }
    let control = Control {
        app: Arc::downgrade(&app),
    };
    Ok((Runtime::new(app), secret, control))
}
