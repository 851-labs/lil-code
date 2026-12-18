//! List and remove idle worktrees owned by this device. Revalidate the
//! shared checkout, Git metadata and files for every removal request.
mod admin;
mod contents;

use super::{Identity, digest, stale};
use crate::{
    Change,
    api::Call,
    error::{Error, Result},
    projects::{
        checkout::{self, identity},
        git::{checked, git, repository},
    },
    threads::busy,
};
use lil_code_protocol::{
    Ack, Location, ManagedList, ManagedQuery, ManagedTree, RemoveTree, Thread,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

struct Cleanup {
    expected_state: String,
    admin: Identity,
    folder: PathBuf,
}

impl Call<'_> {
    pub(crate) fn managed_trees(&self, query: ManagedQuery) -> Result<ManagedList> {
        let root = checkout::resolve(self, &query.project_id, None, false)?;
        let mut worktrees = vec![];
        let deadline = Instant::now() + CLEANUP_TIMEOUT;
        for thread in self.db.list::<Thread>("thread")? {
            let Some(base) = &thread.base_commit else {
                continue;
            };
            if thread.project_id != query.project_id
                || query
                    .thread_id
                    .as_ref()
                    .is_some_and(|id| id != &thread.thread_id)
                || thread.owner_id != self.db.id()
                || !matches!(thread.location, Location::NewWorktree { .. })
                || self
                    .db
                    .local::<String>("checkout", &thread.thread_id)?
                    .as_deref()
                    != self.managed_path(&thread).to_str()
            {
                continue;
            }
            let affected_thread_ids = self.affected(&thread)?;
            let (state, expected_state) =
                match self.cleanup_plan(&root, &thread, &affected_thread_ids, deadline) {
                    Ok(plan) => ("clean", Some(plan.expected_state)),
                    Err(e) if e.code == "busy" => ("busy", None),
                    Err(e) if e.code == "worktree_changed" => ("changed", None),
                    Err(_) => ("unavailable", None),
                };
            worktrees.push(ManagedTree {
                thread_id: thread.thread_id,
                affected_thread_ids,
                base_commit: base.clone(),
                state: state.into(),
                expected_state,
            });
        }
        Ok(ManagedList { worktrees })
    }

    pub(crate) fn remove_tree(&mut self, request: RemoveTree) -> Result<Ack> {
        let root = checkout::resolve(self, &request.project_id, None, false)?;
        let thread: Thread = self.db.get("thread", &request.thread_id)?;
        if thread.project_id != request.project_id || thread.owner_id != self.db.id() {
            return Err(Error::forbidden());
        }
        let deadline = Instant::now() + CLEANUP_TIMEOUT;
        let users = self.affected(&thread)?;
        let plan = self.cleanup_plan(&root, &thread, &users, deadline)?;
        if plan.expected_state != request.expected_state {
            return Err(stale());
        }

        // Reserve the Git index and HEAD through deletion. A commit or
        // checkout made while hashing the tree invalidates the preview.
        let base = thread.base_commit.as_deref().ok_or_else(unavailable)?;
        let _locks = admin::reserve(&root, &plan.folder, base, plan.admin)?;
        if plan.folder
            != checkout::resolve(self, &thread.project_id, Some(&thread.thread_id), true)?
            || !clean(&plan.folder, deadline)?
        {
            return Err(changed());
        }
        // Git also runs its own last check for local changes. In particular
        // do not force through a lock, a submodule or a failed check.
        checked(
            git(&root)
                .args(["worktree", "remove", "--"])
                .arg(&plan.folder),
            deadline,
        )?;
        for id in users {
            self.db.conn.execute(
                "DELETE FROM private WHERE kind IN ('checkout','checkoutIdentity') AND id=?",
                [id],
            )?;
        }
        self.changed = Some(Change::Project(request.project_id));
        Ok(Ack { ok: true })
    }

    fn managed_path(&self, thread: &Thread) -> PathBuf {
        self.db.profile.join("worktrees").join(&thread.thread_id)
    }

    // A child or fork can share the owner's worktree. Include every user
    // in the preview so adding one invalidates an old removal request.
    fn affected(&self, thread: &Thread) -> Result<Vec<String>> {
        let folder = self.managed_path(thread);
        let mut stmt = self
            .db
            .conn
            .prepare("SELECT id FROM private WHERE kind='checkout' AND body=? ORDER BY id")?;
        let users = stmt
            .query_map([serde_json::to_string(&folder)?], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(users)
    }

    fn idle_turns<'a>(
        &self,
        thread: &Thread,
        users: &'a [String],
    ) -> Result<Vec<(&'a str, String)>> {
        if thread.status.active() {
            return Err(busy());
        }
        let mut turns = Vec::with_capacity(users.len());
        for id in users {
            let user: Thread = self.db.get("thread", id)?;
            if user.project_id != thread.project_id || user.owner_id != self.db.id() {
                return Err(unavailable());
            }
            if user.status.active() {
                return Err(busy());
            }
            crate::threads::queue::ensure_empty(self.db, id).map_err(|_| busy())?;
            turns.push((id.as_str(), user.turn_id));
        }
        Ok(turns)
    }

    fn cleanup_plan(
        &self,
        root: &Path,
        thread: &Thread,
        users: &[String],
        deadline: Instant,
    ) -> Result<Cleanup> {
        let turns = self.idle_turns(thread, users)?;
        if !matches!(thread.location, Location::NewWorktree { .. })
            || Uuid::parse_str(&thread.thread_id).is_err()
            || Instant::now() >= deadline
        {
            return Err(unavailable());
        }
        let base = thread.base_commit.as_deref().ok_or_else(unavailable)?;
        if !matches!(base.len(), 40 | 64) || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(unavailable());
        }
        let folder = checkout::resolve(self, &thread.project_id, Some(&thread.thread_id), true)?;
        if folder != self.managed_path(thread)
            || folder.canonicalize().ok().as_ref() != Some(&folder)
        {
            return Err(unavailable());
        }
        let admin = admin::verify(root, &folder, base)?;
        if !repository(root, deadline)? || !repository(&folder, deadline)? {
            return Err(unavailable());
        }
        if !base_reachable(root, base, deadline)? || !clean(&folder, deadline)? {
            return Err(changed());
        }
        let index = contents::verify(&folder, deadline)?;
        let state = (
            &thread.thread_id,
            &thread.turn_id,
            turns,
            base,
            identity(&folder)?,
            admin,
            index,
        );
        Ok(Cleanup {
            expected_state: digest(serde_json::to_vec(&state)?),
            admin,
            folder,
        })
    }
}

// The initial commit must remain reachable outside this worktree.
fn base_reachable(root: &Path, base: &str, deadline: Instant) -> Result<bool> {
    Ok(checked(
        git(root).args([
            "rev-list",
            "--max-count=1",
            base,
            "--not",
            "--branches",
            "--tags",
            "--remotes",
        ]),
        deadline,
    )?
    .is_empty())
}

fn clean(folder: &Path, deadline: Instant) -> Result<bool> {
    Ok(checked(
        git(folder).args([
            "status",
            "--porcelain=v1",
            "-z",
            "--ignored",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ]),
        deadline,
    )?
    .is_empty())
}

fn unavailable() -> Error {
    Error::conflict(
        "worktree_unavailable",
        "Cannot verify this managed worktree",
    )
}

fn changed() -> Error {
    Error::conflict(
        "worktree_changed",
        "Keep this worktree until its files, commits and Git state have been reviewed",
    )
}
