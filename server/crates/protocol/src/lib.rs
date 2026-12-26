//! Version 1 client messages for Miso.
//!
//! This crate performs no I/O and does not depend on a running server, SQLite
//! or provider binaries. Wire types are available at the crate root.
//! The error module holds the sanitized errors shared by server components.
//!
//! Use [`Hello`] to check the protocol version and [`Description`] to inspect
//! an operation. [`StartThread`] and [`StartTurn`] both return a [`Receipt`].
//! After a [`Refresh`], request a new [`Snapshot`] to read the latest history.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

// V1 clients consume field descriptions through API discovery. An empty
// Schemars description on a type keeps its Rust documentation out of those
// existing JSON schemas, while preserving all field and variant descriptions.

mod accounts;
mod approvals;
mod attachments;
mod changes;
mod common;
mod delegation;
mod devices;
mod discovery;
pub mod error;
mod events;
mod extensions;
mod files;
mod grants;
mod history;
mod imports;
mod input;
mod inspect;
mod interaction;
mod mcp;
pub mod methods;
mod projects;
mod pulls;
mod queue;
mod remote;
mod restore;
mod sidebar;
mod tasks;
mod terminal;
mod threads;
mod vcs;

pub use accounts::*;
pub use approvals::*;
pub use attachments::*;
pub use changes::*;
pub use common::*;
pub use delegation::*;
pub use devices::*;
pub use discovery::*;
pub use events::*;
pub use extensions::*;
pub use files::*;
pub use grants::*;
pub use history::*;
pub use imports::*;
pub use inspect::*;
pub use interaction::*;
pub use mcp::*;
pub use projects::*;
pub use pulls::*;
pub use queue::*;
pub use remote::*;
pub use restore::*;
pub use sidebar::*;
pub use tasks::*;
pub use terminal::*;
pub use threads::*;
pub use vcs::*;
