//! Bind the runtime's validators to the encrypted store at one boundary.

pub(crate) mod replica;
pub(crate) use miso_store::{Db, Lookup, ReceiptKey};

// Replica tests need exact wire objects, including bodies that cannot decode
// into the production type. Keep these keys out of normal reads and writes.
#[cfg(test)]
pub(crate) mod fixtures {
    use miso_store::kinds::{Shared, wire};
    use serde_json::Value;

    pub(crate) const ACCOUNT: Shared<Value> = Shared::new(wire::ACCOUNT);
    pub(crate) const PREFERENCE: Shared<Value> = Shared::new(wire::PREFERENCE);
    pub(crate) const PROJECT: Shared<Value> = Shared::new(wire::PROJECT);
    pub(crate) const THREAD: Shared<Value> = Shared::new(wire::THREAD);
    pub(crate) const TURN: Shared<Value> = Shared::new(wire::TURN);
    pub(crate) const ITEM: Shared<Value> = Shared::new(wire::ITEM);
    pub(crate) const INTERACTION: Shared<Value> = Shared::new(wire::INTERACTION);
    pub(crate) const PATCH: Shared<Value> = Shared::new(wire::PATCH);
    pub(crate) const ATTACHMENT: Shared<Value> = Shared::new(wire::ATTACHMENT);
}
