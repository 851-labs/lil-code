//! Local Git operations on trusted, explicitly registered checkout roots.
mod checkout;
mod origin;
mod patch;
mod process;
mod review;
#[cfg(test)]
mod tests;

use crate::{Checkout, Error, Result, restore::Snapshot};
use std::{path::Path, process::Command, time::Instant};

use checkout::prepare;
pub(crate) use checkout::{head, pointer, repository};
pub(crate) use process::{Output, checked, diff, git, run, run_with_input};
pub use review::Changes;
use review::{baseline, changes};

pub(crate) fn unavailable() -> Error {
    Error::GitUnavailable
}

/// Run a trusted Git companion command with bounded I/O and a shared deadline.
///
/// The caller selects and validates the executable, clears the environment
/// and sets the arguments and working directory. This only handles the pipes,
/// process group and deadline. It never interprets client input as arguments.
pub fn run_helper(
    command: &mut Command,
    input: &[u8],
    limit: usize,
    deadline: Instant,
) -> Result<Vec<u8>> {
    let output = run_with_input(command, limit, deadline, Some(input))?;
    if output.truncated || !output.status.success() {
        return Err(unavailable());
    }
    Ok(output.bytes)
}

/// A one-turn, in-memory starting point, including bounded, zeroized copies
/// of preexisting edits. Never persist this value.
pub struct Baseline {
    checkout: Checkout,
    before: review::Baseline,
    snapshot: Option<Snapshot>,
}

impl Checkout {
    /// Capture the turn's comparison base. Ask for a restore checkpoint only
    /// when edits are allowed. Missing checkpoint data does not hide a diff.
    pub fn baseline(self, allow_restore: bool) -> Result<Baseline> {
        self.verify_root()?;
        let before = baseline(&self.path)?;
        let snapshot = if allow_restore {
            Snapshot::capture(&self.path).ok()
        } else {
            None
        };
        Ok(Baseline {
            checkout: self,
            before,
            snapshot,
        })
    }

    /// Create a detached worktree outside the project at a caller-reserved
    /// destination. Return the resolved commit, never an unresolved branch.
    pub fn prepare_worktree(&self, destination: &Path, base: &str) -> Result<String> {
        self.verify_root()?;
        prepare(&self.path, destination, base)
    }
}

impl Baseline {
    /// Collect only this turn's edits. A missing result means review was
    /// unavailable. An empty file list in a complete review means no edits.
    pub fn finish(self) -> Result<Option<Changes>> {
        self.checkout.verify_root()?;
        let root = &self.checkout.path;
        let Some(mut review) = changes(root, &self.before)? else {
            return Ok(None);
        };
        review.checkpoint = self
            .snapshot
            .and_then(|snapshot| snapshot.finish(root, &review.files).ok())
            .filter(|checkpoint| !checkpoint.is_empty());
        self.checkout.verify_root()?;
        Ok(Some(review))
    }
}
