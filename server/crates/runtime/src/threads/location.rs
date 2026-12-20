//! Resolve the local directory and exclude overlapping writers before
//! admitting a turn. A new worktree is reserved before Git creates it.

use super::busy;
use crate::{
    db::Db,
    error::{Error, Result},
    projects::checkout::{self, absent},
    sandbox, terminal,
    threads::delegation,
    worker::Worktree,
};
use lil_code_protocol::{Access, Location, Thread};
use std::path::{Path, PathBuf};

const MAX_ACTIVE: usize = 16;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Start {
    New,
    Branch,
    Delegate,
    Resume,
}

impl Start {
    fn classify(db: &Db, thread: &Thread, number: u64) -> Result<Self> {
        if delegation::is_child(db, &thread.thread_id)? {
            if number != 1 {
                return Err(delegation::single_turn());
            }
            return Ok(Self::Delegate);
        }
        // A branch inherits checkout authority but its first execution must
        // start a fresh provider session, even when retrying the first turn.
        match &thread.origin {
            None if number == 1 => Ok(Self::New),
            Some(origin) if origin.inherited_turns.checked_add(1) == Some(number) => {
                Ok(Self::Branch)
            }
            _ => Ok(Self::Resume),
        }
    }
}

pub(super) struct Target {
    pub start: Start,
    pub folder: PathBuf,
    pub worktree: Option<Worktree>,
}

impl Target {
    pub(super) fn resolve(
        db: &Db,
        terminals: &terminal::Registry,
        thread: &Thread,
        number: u64,
    ) -> Result<Self> {
        let start = Start::classify(db, thread, number)?;
        let active = db
            .list::<Thread>("thread")?
            .into_iter()
            .filter(|other| other.owner_id == thread.owner_id && other.status.active())
            .collect::<Vec<_>>();
        if active.len() >= MAX_ACTIVE {
            return Err(busy());
        }
        // Merely organizing a conversation under a project must never open
        // its directory, create a checkout, or require a local path binding.
        if thread.access == Access::None {
            if start == Start::New && !matches!(thread.location, Location::Local) {
                return Err(Error::invalid("A new worktree requires project access"));
            }
            return Ok(Self {
                start,
                folder: PathBuf::new(),
                worktree: None,
            });
        }
        let project = thread
            .project_id
            .as_deref()
            .ok_or_else(|| Error::invalid("Choose a project for file access"))?;
        let (root, source) = checkout::root(db, project)?;
        let base = match &thread.location {
            Location::NewWorktree { base } if thread.base_commit.is_none() => Some(base),
            _ => None,
        };
        let id = &thread.thread_id;
        // Bind an initially text-only conversation on first access. Keep
        // this identity across downgrades, even if a worktree is removed.
        let pinned = db.local::<(u64, u64)>("source", id)?;
        let first_binding =
            start == Start::New || (pinned.is_none() && matches!(thread.location, Location::Local));
        if first_binding {
            db.remember("source", id, &source)?;
        } else if pinned != Some(source) || (start != Start::Branch && base.is_some()) {
            return Err(absent());
        }
        let target = if let Some(base) = base {
            Self {
                start,
                folder: db.profile().join("worktrees").join(id),
                worktree: Some(Worktree {
                    root,
                    base: base.clone(),
                }),
            }
        } else if first_binding {
            db.remember("checkoutIdentity", id, &source)?;
            Self {
                start,
                folder: root,
                worktree: None,
            }
        } else {
            Self {
                start,
                folder: checkout::current(db, thread, &root)?,
                worktree: None,
            }
        };
        if thread.access == Access::Edit {
            target.check_writers(db, terminals, active)?;
        }
        Ok(target)
    }

    fn check_writers(
        &self,
        db: &Db,
        terminals: &terminal::Registry,
        active: Vec<Thread>,
    ) -> Result<()> {
        let path = self.folder.to_str().ok_or_else(absent)?;
        if terminal::overlaps(terminals, &self.folder)? {
            return Err(busy());
        }
        for other in active.into_iter().filter(|t| t.access == Access::Edit) {
            let other_path = db
                .local::<String>("checkout", &other.thread_id)?
                .ok_or_else(busy)?;
            if path == other_path {
                return Err(busy());
            }
            // Distinct pending worktree paths are reserved in the disjoint
            // profile. Existing directories also need physical identity checks.
            let other_dir = Path::new(&other_path);
            if self.worktree.is_none()
                && (other_dir.exists() || !matches!(other.location, Location::NewWorktree { .. }))
                && sandbox::overlaps(&self.folder, other_dir).unwrap_or(true)
            {
                return Err(busy());
            }
        }
        Ok(())
    }
}
