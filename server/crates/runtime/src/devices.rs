//! One group per profile. The founder changes the roster. Pairing binds
//! authenticated endpoints to that group. Device membership is separate
//! from API clients, provider accounts and worker authority.
//!
//! Incoming peer requests are dispatched by `wire`. Live commands use the
//! normal API transaction. Pairing and sync use `peer_transaction` below.

mod pairing;
pub(crate) mod remote;
mod roster;
mod sync;
#[cfg(test)]
mod tests;
mod wire;

use crate::{
    App, Change,
    db::Db,
    error::{Error, Result},
};
use lil_code_sync::Error as SyncError;
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{sync::Semaphore, task::JoinSet};
use tokio_util::sync::CancellationToken;

pub(crate) use pairing::join;
pub(crate) use roster::route;
pub(crate) use roster::{address, init};

// Leave one outbound transport slot for an explicit pairing request.
const SYNC_SLOTS: usize = 7;
const POLL_INTERVAL: Duration = Duration::from_secs(1);

impl From<SyncError> for Error {
    fn from(error: SyncError) -> Self {
        match error {
            SyncError::Forbidden => Self::forbidden(),
            SyncError::Missing => Self::missing(),
            SyncError::FounderRemoval => Self::invalid("The founder cannot remove itself"),
            SyncError::GroupFull => Self::invalid("Group is full"),
            SyncError::RosterTooLarge => Self::invalid("Membership record exceeds 2 MiB"),
            SyncError::AddressChanged => Self::conflict(
                "address_changed",
                "Restart with the original paired address",
            ),
            SyncError::AlreadyPaired => Self::conflict(
                "already_paired",
                "Use an unpaired device without a pending invitation",
            ),
            SyncError::PairingFailed => Self::conflict(
                "pairing_failed",
                "Check the invitation, device identity and connection",
            ),
            SyncError::StaleGroup => Self::conflict("stale_group", "Refresh group membership"),
            SyncError::InvalidState => Self::internal(),
        }
    }
}

/// Cursor-only commits do not require refreshing the public snapshots.
struct Update<T> {
    value: T,
    changed: bool,
}

impl App {
    fn transport(&self) -> Result<&crate::transport::Transport> {
        self.net.as_ref().ok_or(Error::conflict(
            "offline",
            "Start this profile with sync enabled",
        ))
    }

    /// Apply membership, records and cursor updates under the same profile
    /// lock. Publish only after SQLite commits, in the order of those commits.
    fn peer_transaction<T>(&self, operation: impl FnOnce(&Db) -> Result<Update<T>>) -> Result<T> {
        let db = self.lock()?;
        let tx = db.transaction()?;
        let update = operation(&db)?;
        tx.commit()?;
        if update.changed {
            self.notify(Change::Refresh);
        }
        Ok(update.value)
    }

    fn sync_targets(&self) -> Result<BTreeMap<String, SocketAddr>> {
        let db = self.lock()?;
        Ok(roster::load(&db)?.into_peers())
    }

    pub(crate) fn start_network(self: &Arc<Self>) {
        let Some(net) = self.net.clone() else { return };
        let weak = Arc::downgrade(self);
        let stop = self.shutdown.clone();
        tokio::spawn(async move {
            let listener = net.clone();
            let serve = listener
                .serve(move |peer, bytes| weak.upgrade()?.incoming(peer.to_string(), &bytes).ok());
            tokio::select! {
                _ = stop.cancelled() => net.close().await,
                _ = serve => {}
            }
        });
        tokio::spawn(poll_group(Arc::downgrade(self), self.shutdown.clone()));
    }
}

/// Queue each active peer at most once. Waiting tasks hold only weak handles,
/// so a disconnected group cannot keep an otherwise closed profile alive.
async fn poll_group(weak: Weak<App>, shutdown: CancellationToken) {
    let slots = Arc::new(Semaphore::new(SYNC_SLOTS));
    let mut working = BTreeSet::new();
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => break,
            _ = tokio::time::sleep(POLL_INTERVAL) => {}
        }
        let Some(app) = weak.upgrade() else { break };
        while let Some(done) = tasks.try_join_next() {
            if let Ok(id) = done {
                working.remove(&id);
            }
        }
        let Ok(targets) = app.sync_targets() else {
            continue;
        };
        for (id, address) in targets {
            if !working.insert(id.clone()) {
                continue;
            }
            let weak = weak.clone();
            let slots = slots.clone();
            tasks.spawn(async move {
                if let Ok(_permit) = slots.acquire_owned().await
                    && let Some(app) = weak.upgrade()
                {
                    // An offline peer is retried on the next poll.
                    let _ = app.sync_peer(&id, address).await;
                }
                id
            });
        }
    }
}
