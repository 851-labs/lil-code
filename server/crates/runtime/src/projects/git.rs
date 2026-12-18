//! Local Git operations on trusted, explicitly registered checkout roots.
//! These calls block. Run them on the blocking pool, never the HTTP executor.

mod checkout;
mod patch;
mod process;
mod review;
#[cfg(test)]
mod tests;

use crate::error::Error;

pub(crate) use checkout::prepare;
pub(crate) use checkout::{head, pointer, repository};
pub(crate) use process::{Output, checked, diff, git, run, run_with_input};
pub(crate) use review::{Baseline, Changes, baseline, changes};

pub(crate) fn unavailable() -> Error {
    Error::conflict("git_unavailable", "Could not inspect this checkout safely")
}
