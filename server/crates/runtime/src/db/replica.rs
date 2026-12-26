//! The same application checks govern local writes and signed replica data.
//! Never accept policy or membership from an incoming batch.

#[cfg(test)]
mod tests;

use super::Db;
use crate::{
    Result, accounts,
    projects::protection,
    threads::{attachments, interaction},
};
use miso_store::replica::{self, Validators};
pub(crate) use miso_store::replica::{Authority, Batch, freeze, prune};

const RULES: Validators = Validators {
    settings: accounts::validate_record,
    attachment: attachments::validate_record,
    entry: interaction::validate,
    safe_patch: protection::safe_patch,
};

pub(crate) fn export_allowed(db: &Db, after: i64, allowed: &Authority<'_>) -> Result<Batch> {
    replica::export_allowed(db, after, allowed, &RULES)
}

pub(crate) fn apply(db: &Db, batch: Batch, allowed: &Authority<'_>) -> Result<usize> {
    replica::apply(db, batch, allowed, &RULES)
}
