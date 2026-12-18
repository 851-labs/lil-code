//! The per-user Lil Code runtime. Embedders call [`open`] once per profile.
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
mod mcp;
mod projects;
mod session;
mod tasks;
mod terminal;
mod threads;
mod worker;

pub use api::{ApiReference, MAX_BODY, api_reference};
pub use app::{Control, open};
pub use lil_code_agents::Providers;
pub use session::{Runtime, Subscription};

use app::{App, Change};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use lil_code_protocol::error;
pub use lil_code_protocol::error::{Error, Kind, Result};
use lil_code_sandbox as sandbox;
use lil_code_transport as transport;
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
