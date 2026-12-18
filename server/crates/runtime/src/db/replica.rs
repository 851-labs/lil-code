//! The same application checks govern local writes and signed replica data.
//! Never accept policy or membership from an incoming batch.

#[cfg(test)]
mod tests;

use super::Db;
use crate::{
    Error, Result, accounts,
    projects::protection,
    threads::{attachments, interaction::History},
};
use lil_code_store::replica::{self, InteractionLinks, Validators};
pub(crate) use lil_code_store::replica::{Authority, Batch, freeze, prune};

const RULES: Validators = Validators {
    settings: accounts::validate_record,
    attachment: attachments::validate_record,
    item: attachments::validate_item,
    interaction: validate_interaction,
    safe_patch: protection::safe_patch,
};

fn validate_interaction(body: &str) -> Result<InteractionLinks> {
    let history: History =
        serde_json::from_str(body).map_err(|_| Error::invalid("Invalid replicated record"))?;
    history.validate()?;
    Ok(InteractionLinks {
        thread_id: history.thread_id,
        turn_id: history.turn_id,
        owner_id: history.owner_id,
    })
}

pub(crate) fn export_allowed(db: &Db, after: i64, allowed: &Authority<'_>) -> Result<Batch> {
    replica::export_allowed(db, after, allowed, &RULES)
}

pub(crate) fn apply(db: &Db, batch: Batch, allowed: &Authority<'_>) -> Result<usize> {
    replica::apply(db, batch, allowed, &RULES)
}
