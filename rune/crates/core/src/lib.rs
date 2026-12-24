//! Headless half of the Rune client. It owns discovery, authority, receipts,
//! tolerant reads and the refresh stream. Nothing here draws or depends on Rune.
//!
//! - [`Api`] sends one request with one authority. It never escalates a
//!   rejected call and never retries a command on its own.
//! - [`Prepared`] freezes a mutation. [`Outbox`] keeps it privately until the
//!   server confirms or definitively rejects it.
//! - [`Link`] carries results back to state on the UI thread.
//! - [`model`] preserves statuses and events this build doesn't recognize.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod api;
pub mod failure;
mod feed;
mod gate;
mod link;
pub mod model;
mod outbox;
mod reply;
mod secrets;
mod service;
#[cfg(any(test, feature = "testing"))]
#[allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]
pub mod testing;

pub use api::{Api, Authority, Call, Host, Reach};
pub use failure::{Failure, Recovery, ServiceProblem};
pub use feed::{Pulse, follow};
pub use gate::Gate;
pub use lil_code_protocol as protocol;
pub use link::{Inbox, Job, Link, link};
pub use outbox::{Outbox, Place, Prepared, fresh_id};
pub use reply::decode;
pub use secrets::{MemorySecrets, SecretStore};
pub use service::{
    Endpoint, Helper, Launch, Profile, ServiceState, connect_direct, connect_managed, refuses,
};
