//! In-memory Unix PTYs for a single local host.
//!
//! Shells run with the host user's full permissions. The caller authorizes
//! access, checks the directory again before writes, and decides when to
//! publish a newly opened shell or deliver queued input. Sessions survive a
//! client disconnect, but neither history nor input is persisted.

#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod error;
mod history;
mod input;
mod pty;
mod registry;
mod session;

pub use error::Error;
pub use input::Input;
pub use pty::Size;
pub use registry::{Opening, Registry};
pub use session::{Origin, PendingInput, Session};

type Result<T> = std::result::Result<T, Error>;
