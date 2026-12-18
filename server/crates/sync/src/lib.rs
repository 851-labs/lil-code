//! Signed membership, pairing and replication for direct device connections.
//!
//! Callers supply authenticated peer identities, timestamps and the profile
//! signing key. They commit membership, invitation use and cursor changes
//! together with replicated records before publishing or answering the peer.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod error;
mod membership;
mod pairing;
mod replication;
mod wire;

pub use error::Error;
pub use membership::{Group, Signed, listen_address};
pub use pairing::{Admission, Join, PendingInvite, Redemption};
pub use replication::{Page, Progress, PullPlan};
pub use wire::{Reply, Request};

type Result<T> = std::result::Result<T, Error>;
