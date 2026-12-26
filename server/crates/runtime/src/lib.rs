//! The per-user Miso runtime. Embedders call [`open`] once per profile.
//!
//! Local clients and paired devices use a single dispatcher. Commands,
//! execution, device membership and durable receipts share a profile lifetime.

#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod accounts;
mod api;
mod app;
mod commit;
mod db;
mod devices;
mod extensions;
mod journal;
mod live;
mod mcp;
mod projects;
mod session;
mod tasks;
mod terminal;
mod threads;
mod worker;

pub use api::{ApiReference, MAX_BODY, api_reference};
pub use app::{Control, open};
pub use journal::Frame;
pub use miso_agents::Providers;
pub use session::{Changes, Runtime, Subscription, Update};

use app::{App, Change};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use miso_protocol::error;
pub use miso_protocol::error::{Error, Kind, Result};
use miso_sandbox as sandbox;
use miso_transport as transport;
use std::time::{SystemTime, UNIX_EPOCH};

fn token() -> String {
    B64.encode(rand::random::<[u8; 32]>())
}

fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
