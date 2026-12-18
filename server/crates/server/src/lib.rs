//! The per-user Lil Code server. Embedders call [`open`] once per profile.
//!
//! All API clients use the same authenticated HTTP router. Server state,
//! execution, device membership and durable receipts share a profile lifetime.

#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod accounts;
mod api;
mod app;
mod attachments;
mod checkout;
mod db;
mod delegation;
mod devices;
mod error;
mod extensions;
mod files;
mod git;
mod history;
mod http;
mod imports;
mod inspect;
mod interaction;
mod mcp;
mod projects;
mod protection;
mod pulls;
mod queue;
mod remote;
mod replica;
mod restore;
mod tasks;
mod terminal;
mod threads;
mod vcs;
mod worker;

pub use api::{ApiReference, api_reference};
pub use app::{Control, open};
pub use worker::Providers;

use app::{App, Change};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use error::{Error, Result};
use lil_code_sandbox as sandbox;
use lil_code_transport as transport;

fn token() -> String {
    B64.encode(rand::random::<[u8; 32]>())
}

fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}
