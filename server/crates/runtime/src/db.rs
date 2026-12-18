//! Bind the runtime's validators to the encrypted store at one boundary.

pub(crate) mod replica;
pub(crate) use lil_code_store::{Db, Lookup, ReceiptKey};
