//! Bidirectional sync between two active full members. A pull carries the
//! requester's cursor in the responder's SQL sequence. A page carries the
//! reverse cursor as well, allowing an immediate push over a fresh exchange.
//! A membership change invalidates both cursors.

use super::{
    Signed, Update, stale,
    wire::{Reply, Request},
};
use crate::{
    App,
    db::{
        Db,
        replica::{self, Batch},
    },
    error::{Error, Result},
    now,
};
use std::{net::SocketAddr, sync::Arc};

const MAX_ROUNDS: usize = 16;
const LAST_SYNC_INTERVAL_MS: u64 = 30_000;

fn cursor(db: &Db, peer: &str) -> Result<i64> {
    Ok(db.local("cursor", peer)?.unwrap_or_default())
}

/// Respond only under a common founder-signed roster. If the sender is
/// behind, return local membership and let it restart from a fresh cursor.
pub(super) fn pull(db: &Db, peer: &str, membership: Signed, after: i64) -> Result<Update<Reply>> {
    let local = Signed::load(db)?;
    let changed = membership.install_if_newer(&local, db, peer)?;
    let current = if changed { &membership } else { &local };
    current.roster.authorize(peer)?;
    let value = if current.signature != membership.signature {
        Reply::Members(local)
    } else {
        let batch = replica::export_allowed(db, after, &current.roster.authority())?;
        Reply::Page {
            generation: current.roster.generation,
            after: cursor(db, peer)?,
            batch,
        }
    };
    Ok(Update { value, changed })
}

/// Pull responses and incoming pushes share this admission check. Moving
/// the cursor and applying the signed records are a single transaction.
pub(super) fn receive(
    db: &Db,
    peer: &str,
    generation: u64,
    after: i64,
    batch: Batch,
) -> Result<bool> {
    let group = Signed::load(db)?.roster;
    group.authorize(peer)?;
    if group.generation != generation || cursor(db, peer)? != after || !batch.continues_from(after)
    {
        return Err(stale());
    }
    let through = batch.through;
    let count = replica::apply(db, batch, &group.authority())?;
    if through > after {
        db.remember("cursor", peer, &through)?;
    }
    Ok(count > 0)
}

/// Plans the next network operations. It owns all data needed after releasing
/// the profile lock.
struct Progress {
    more: bool,
    push: Option<Request>,
}

fn handle_reply(db: &Db, peer: &str, from: i64, reply: Reply) -> Result<Update<Progress>> {
    match reply {
        Reply::Members(membership) => {
            if !membership.install_if_newer(&Signed::load(db)?, db, peer)? {
                return Err(stale());
            }
            Ok(Update {
                value: Progress {
                    more: true,
                    push: None,
                },
                changed: true,
            })
        }
        Reply::Page {
            generation,
            after,
            batch,
        } => {
            let peer_has_more = batch.more;
            let changed = receive(db, peer, generation, from, batch)?;
            let local = Signed::load(db)?;
            let outgoing = replica::export_allowed(db, after, &local.roster.authority())?;
            let more = peer_has_more || outgoing.more;
            let push = (outgoing.through > after).then_some(Request::Push {
                generation,
                after,
                batch: outgoing,
            });
            Ok(Update {
                value: Progress { more, push },
                changed,
            })
        }
        Reply::Remote(_) | Reply::Stored => Err(stale()),
    }
}

/// A device may have been removed during the previous network round trip.
fn check_membership(db: &Db, peer: &str, generation: u64) -> Result<()> {
    let current = Signed::load(db)?.roster;
    current.authorize(peer)?;
    if current.generation != generation {
        return Err(stale());
    }
    Ok(())
}

impl App {
    pub(super) async fn sync_peer(self: &Arc<Self>, id: &str, address: SocketAddr) -> Result<()> {
        // Never retain a database guard over network I/O. Concurrent pulls
        // and pushes that advanced our cursor make an earlier reply stale.
        for _ in 0..MAX_ROUNDS {
            let (membership, from) = {
                let db = self.lock()?;
                let group = Signed::load(&db)?;
                group.roster.authorize(id)?;
                (group, cursor(&db, id)?)
            };
            let generation = membership.roster.generation;
            let request = Request::Pull {
                membership,
                after: from,
            };
            let reply = self.exchange(id, address, request).await?;
            let app = self.clone();
            let peer = id.to_owned();
            let next = tokio::task::spawn_blocking(move || {
                app.peer_transaction(|db| handle_reply(db, &peer, from, reply))
            })
            .await
            .map_err(|_| Error::internal())??;

            if let Some(push) = next.push {
                {
                    let db = self.lock()?;
                    check_membership(&db, id, generation)?;
                }
                if !matches!(self.exchange(id, address, push).await?, Reply::Stored) {
                    return Err(stale());
                }
            }
            if !next.more {
                let db = self.lock()?;
                check_membership(&db, id, generation)?;
                // Only acknowledge successful exchanges. Coalesce idle writes
                // to avoid one FULL WAL sync per peer every second.
                let last = db.local::<u64>("syncTime", id)?.unwrap_or_default();
                if now().saturating_sub(last) >= LAST_SYNC_INTERVAL_MS {
                    db.remember("syncTime", id, &now())?;
                }
                break;
            }
        }
        Ok(())
    }
}
