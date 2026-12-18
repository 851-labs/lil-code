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

mod membership;
mod pairing;
mod replication;
mod wire;

pub use membership::{Group, Signed, listen_address};
pub use pairing::{Admission, Join, PendingInvite, Redemption};
pub use replication::{Page, Progress, PullPlan};
pub use wire::{Reply, Request};

type Result<T> = std::result::Result<T, Error>;

/// Membership and exchange failures. No variant carries an invitation,
/// untrusted peer text, device key or replicated data.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    /// Invalid signature, missing membership or insufficient authority.
    #[error("Device is not authorized")]
    Forbidden,
    /// The founder cannot remove its own identity.
    #[error("The founder cannot remove itself")]
    FounderRemoval,
    /// The requested device is absent from the active roster.
    #[error("No matching device")]
    Missing,
    /// The current group already has the maximum number of active peers.
    #[error("Group is full")]
    GroupFull,
    /// The signed membership would exceed the v1 size limit.
    #[error("Membership record exceeds 2 MiB")]
    RosterTooLarge,
    /// The signed address of a paired device changed.
    #[error("Restart with the original paired address")]
    AddressChanged,
    /// A paired or currently inviting profile cannot join another group.
    #[error("Use an unpaired device without a pending invitation")]
    AlreadyPaired,
    /// An invitation or the response could not be authenticated.
    #[error("Check the invitation, device identity and connection")]
    PairingFailed,
    /// A membership change or concurrent exchange invalidated this round.
    #[error("Refresh group membership")]
    StaleGroup,
    /// A bounded counter or the membership encoding could not be produced.
    #[error("Could not encode membership state")]
    InvalidState,
}
