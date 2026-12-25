//! Bind the runtime's validators to the encrypted store at one boundary.

pub(crate) mod replica;
pub(crate) use miso_store::{Db, Lookup, ReceiptKey};
