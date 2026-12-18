//! Lil Code's local server and API reference.
//!
//! [`open`] unlocks a profile. Use the [HTTP API](https://code.lil.tech/protocol)
//! to control it from the CLI or another client.
//!
//! For a separate process, use [`Client`] with the typed [`protocol::methods`].

#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

pub use lil_code_client as client;
pub use lil_code_client::Client;
pub use lil_code_protocol as protocol;
pub use lil_code_server::{ApiReference, Control, Loopback, Providers, api_reference, open};
