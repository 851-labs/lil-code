//! One signed position per item lets unrelated offline moves merge. Equal
//! positions sort by ID, so two devices inserting in the same gap converge.

use crate::{Error, Result};

const STEP: i64 = 1 << 32;

pub(super) struct Entry {
    pub id: String,
    pub position: i64,
}

/// Insert relative to a visible neighbor. Input is sorted by (position, id).
/// Usually a drag writes just the moved row. If a gap has no integer left,
/// space the list out again in the caller's transaction.
pub(super) fn place(
    mut rows: Vec<Entry>,
    id: &str,
    before: Option<&str>,
    mut save: impl FnMut(&str, i64) -> Result<()>,
) -> Result<()> {
    if before == Some(id) {
        return Err(Error::invalid("An item cannot precede itself"));
    }
    rows.retain(|row| row.id != id);
    let index = match before {
        None => rows.len(),
        Some(anchor) => rows
            .iter()
            .position(|row| row.id == anchor)
            .ok_or_else(|| {
                Error::conflict(
                    "stale_placement",
                    "Refresh the list before moving this item",
                )
            })?,
    };
    let (left, right) = rows.split_at(index);
    let position = match (left.last(), right.first()) {
        (None, None) => Some(0),
        (Some(a), None) => a.position.checked_add(STEP),
        (None, Some(b)) => b.position.checked_sub(STEP),
        (Some(a), Some(b)) => {
            let middle = a.position.midpoint(b.position);
            (a.position < middle && middle < b.position).then_some(middle)
        }
    };
    if let Some(position) = position {
        return save(id, position);
    }
    let ids = left
        .iter()
        .map(|r| r.id.as_str())
        .chain([id])
        .chain(right.iter().map(|r| r.id.as_str()));
    for (i, key) in ids.enumerate() {
        let position = i64::try_from(i)
            .ok()
            .and_then(|n| n.checked_mul(STEP))
            .ok_or_else(Error::internal)?;
        save(key, position)?;
    }
    Ok(())
}
