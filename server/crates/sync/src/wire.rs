//! One JSON request and reply per authenticated v1 exchange. The generic
//! payloads keep signed record encoding in the store and command dispatch
//! in the server. These envelopes never carry a sender identity.

use crate::{Join, Signed};
use serde::{Deserialize, Serialize};

/// Peer request with store-specific batch `B` and live command `C`.
#[derive(Serialize, Deserialize)]
pub enum Request<B, C> {
    /// A live command for the execution owner, outside replication.
    Remote(Box<C>),
    /// Redeem a short-lived invitation.
    Join(Join),
    /// Request records under a common signed membership.
    Pull {
        /// The requester's current founder-signed roster.
        membership: Signed,
        /// Last committed sequence in the responder's store.
        after: i64,
    },
    /// Send a page in the reverse direction after a pull.
    Push {
        /// Membership version under which the records were exported.
        generation: u64,
        /// Sequence the receiver must already have committed.
        after: i64,
        /// A bounded page of signed records.
        batch: B,
    },
}

/// Peer reply with store-specific batch `B` and live command result `R`.
#[derive(Serialize, Deserialize)]
pub enum Reply<B, R> {
    /// A direct owner response, never a replication acknowledgement.
    Remote(R),
    /// Invitation welcome or response to a stale membership.
    Members(Signed),
    /// Reply to a pull that shares the same signed membership.
    Page {
        /// Membership version under which the records were exported.
        generation: u64,
        /// Reverse cursor in the requester's store, for the next push.
        after: i64,
        /// A bounded page of signed records.
        batch: B,
    },
    /// The peer committed a push.
    Stored,
}
