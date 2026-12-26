//! Execute the protocol's plans under a profile lock. Release the guard
//! before each network operation and check current membership on return.

use super::{
    Impact, Update, remote,
    roster::{authority, install, load},
    wire::Reply,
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
use miso_store::kinds::{self, wire};
use miso_sync::{Error as SyncError, Group, PullPlan, Signed};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, sync::Arc};

const MAX_ROUNDS: usize = 16;
const LAST_SYNC_INTERVAL_MS: u64 = 30_000;

type Progress = miso_sync::Progress<Page, remote::Packet>;

/// Adapt the store's signed records without changing a byte on the wire.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Page(pub(super) Batch);

impl miso_sync::Page for Page {
    fn through(&self) -> i64 {
        self.0.through
    }

    fn more(&self) -> bool {
        self.0.more
    }

    fn continues_from(&self, after: i64) -> bool {
        self.0.continues_from(after)
    }
}

fn cursor(db: &Db, peer: &str) -> Result<i64> {
    Ok(db.read_local(kinds::CURSOR, peer)?.unwrap_or_default())
}

pub(super) fn pull(db: &Db, peer: &str, membership: Signed, after: i64) -> Result<Update<Reply>> {
    match load(db)?.plan_pull(peer, membership)? {
        PullPlan::Members(signed) => Ok(Update {
            value: Reply::Members(signed),
            impact: Impact::None,
        }),
        PullPlan::Page { group, changed } => {
            if changed {
                install(db, &group)?;
            }
            let batch = replica::export_allowed(db, after, &authority(&group))?;
            let value = Reply::Page {
                generation: group.generation(),
                after: cursor(db, peer)?,
                batch: Page(batch),
            };
            let impact = if changed {
                Impact::Authority
            } else {
                Impact::None
            };
            Ok(Update { value, impact })
        }
    }
}

/// Both pull responses and incoming pushes use the same transaction to
/// admit the page, merge signed records and advance the cursor.
pub(super) fn receive(
    db: &Db,
    peer: &str,
    generation: u64,
    after: i64,
    batch: Page,
) -> Result<Update<Group>> {
    let group = load(db)?;
    let advance = group.receive(peer, generation, cursor(db, peer)?, after, &batch)?;
    // The merge verifies the whole page and reports a count, not which rows
    // won. Retire workers on mixed or unfamiliar pages, even if the account
    // or project row might have lost. Only the original writer owns history.
    let refresh_only = batch.0.record_kinds().all(|kind| {
        matches!(
            kind,
            wire::PREFERENCE
                | wire::PIN
                | wire::ORGANIZATION
                | wire::TITLE
                | wire::GROUPING
                | wire::SECTION
                | wire::SECTION_ORDER
                | wire::SECTION_MEMBER
                | wire::MEMBER_ORDER
                | wire::PIN_ORDER
                | wire::THREAD
                | wire::TURN
                | wire::ITEM
                | wire::INTERACTION
                | wire::ATTACHMENT
                | wire::PATCH
        )
    });
    let count = replica::apply(db, batch.0, &authority(&group))?;
    if let Some(through) = advance {
        db.write_local(kinds::CURSOR, peer, &through)?;
    }
    let impact = if count == 0 {
        Impact::None
    } else if refresh_only {
        Impact::Refresh
    } else {
        Impact::Authority
    };
    Ok(Update {
        value: group,
        impact,
    })
}

fn handle_reply(db: &Db, peer: &str, from: i64, reply: Reply) -> Result<Update<Progress>> {
    match reply {
        Reply::Members(membership) => {
            let group = load(db)?.refresh(peer, membership)?;
            install(db, &group)?;
            Ok(Update {
                value: Progress::restart(),
                impact: Impact::Authority,
            })
        }
        Reply::Page {
            generation,
            after,
            batch,
        } => {
            let peer_has_more = batch.0.more;
            let Update {
                value: group,
                impact,
            } = receive(db, peer, generation, from, batch)?;
            let outgoing = replica::export_allowed(db, after, &authority(&group))?;
            let value = Progress::after_page(generation, after, peer_has_more, Page(outgoing));
            Ok(Update { value, impact })
        }
        Reply::Remote(_) | Reply::Stored => Err(SyncError::StaleGroup.into()),
    }
}

impl App {
    pub(super) async fn sync_peer(self: &Arc<Self>, id: &str, address: SocketAddr) -> Result<()> {
        // Never retain a database guard over network I/O. Concurrent pulls
        // and pushes that advanced our cursor make an earlier reply stale.
        for _ in 0..MAX_ROUNDS {
            let (request, generation, from) = {
                let db = self.lock()?;
                let group = load(&db)?;
                let from = cursor(&db, id)?;
                let generation = group.generation();
                (group.pull(id, from)?, generation, from)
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
                    load(&db)?.check_generation(id, generation)?;
                }
                if !matches!(self.exchange(id, address, push).await?, Reply::Stored) {
                    return Err(SyncError::StaleGroup.into());
                }
            }
            if !next.more {
                let db = self.lock()?;
                load(&db)?.check_generation(id, generation)?;
                // Only acknowledge successful exchanges. Coalesce idle writes
                // to avoid one FULL WAL sync per peer every second.
                let last = db.read_local(kinds::SYNC_TIME, id)?.unwrap_or_default();
                if now().saturating_sub(last) >= LAST_SYNC_INTERVAL_MS {
                    db.write_local(kinds::SYNC_TIME, id, &now())?;
                }
                break;
            }
        }
        Ok(())
    }
}
