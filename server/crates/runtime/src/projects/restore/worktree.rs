//! List and remove idle worktrees owned by this device. Revalidate the
//! shared checkout, Git metadata and files for every removal request.
mod bindings;

use crate::{
    Change,
    commit::HostWrite,
    error::{Error, Result},
    projects::checkout,
    threads::busy,
};
use miso_projects::{Checkout, Cleanup, CleanupScope, Error as ProjectError};
use miso_protocol::{Ack, Location, ManagedList, ManagedQuery, ManagedTree, RemoveTree, Thread};
use miso_store::kinds;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use uuid::Uuid;

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

impl checkout::Access<'_> {
    pub(crate) fn managed_trees(&self, query: ManagedQuery) -> Result<ManagedList> {
        let root = checkout::trusted(self, &query.project_id, None, false)?;
        let mut worktrees = vec![];
        let deadline = Instant::now() + CLEANUP_TIMEOUT;
        for thread in self.db.list(kinds::THREAD)? {
            let Some(base) = &thread.base_commit else {
                continue;
            };
            if !self.permits_thread(&query.project_id, &thread)
                || query
                    .thread_id
                    .as_ref()
                    .is_some_and(|id| id != &thread.thread_id)
                || thread.owner_id != self.db.id()
                || !matches!(thread.location, Location::NewWorktree { .. })
                || self
                    .db
                    .read_local(kinds::CHECKOUT, &thread.thread_id)?
                    .as_deref()
                    .and_then(std::path::Path::to_str)
                    != self.managed_path(&thread).to_str()
            {
                continue;
            }
            let Some(users) = self.affected(&thread)? else {
                continue;
            };
            let (state, expected_state) = match self.cleanup_plan(&root, &thread, &users, deadline)
            {
                Ok(plan) => ("clean", Some(plan.expected_state().to_owned())),
                Err(e) if e.code == "busy" => ("busy", None),
                Err(e) if e.code == "worktree_changed" => ("changed", None),
                Err(_) => ("unavailable", None),
            };
            worktrees.push(ManagedTree {
                thread_id: thread.thread_id,
                affected_thread_ids: users.into_iter().map(|user| user.thread_id).collect(),
                base_commit: base.clone(),
                state: state.into(),
                expected_state,
            });
        }
        Ok(ManagedList { worktrees })
    }

    pub(crate) fn remove_tree(&self, request: RemoveTree, write: HostWrite<'_>) -> Result<Ack> {
        let root = checkout::trusted(self, &request.project_id, None, false)?;
        let thread: Thread = self.db.read(kinds::THREAD, &request.thread_id)?;
        if !self.permits_thread(&request.project_id, &thread) || thread.owner_id != self.db.id() {
            return Err(Error::forbidden());
        }
        let deadline = Instant::now() + CLEANUP_TIMEOUT;
        let users = self.affected(&thread)?.ok_or_else(Error::forbidden)?;
        let plan = self.cleanup_plan(&root, &thread, &users, deadline)?;
        // Recheck authority and overlapping writers while Git's HEAD and
        // index are reserved against a concurrent checkout or commit.
        let reserved = plan.reserve(&request.expected_state)?;
        let authorized =
            checkout::trusted(self, &request.project_id, Some(&thread.thread_id), true)?;
        let path = self.managed_path(&thread);
        write.apply(Some(Change::Project(request.project_id)), || {
            let ids = users.into_iter().map(|user| user.thread_id).collect();
            bindings::remove(self.db, &path, ids, || reserved.remove(&authorized))?;
            Ok(Ack { ok: true })
        })
    }

    fn managed_path(&self, thread: &Thread) -> PathBuf {
        self.db.profile().join("worktrees").join(&thread.thread_id)
    }

    // A child or fork can share the owner's worktree. Never disclose a
    // partial list or authorize a removal that affects a hidden thread.
    fn affected(&self, thread: &Thread) -> Result<Option<Vec<Thread>>> {
        let project = thread.project_id.as_deref().ok_or_else(unavailable)?;
        let ids = self.db.checkout_users(&self.managed_path(thread))?;
        let mut users = Vec::with_capacity(ids.len());
        for id in ids {
            let user: Thread = self.db.read(kinds::THREAD, &id)?;
            if !self.permits_thread(project, &user)
                || user.owner_id != self.db.id()
                || user.thread_id != id
            {
                return Ok(None);
            }
            users.push(user);
        }
        Ok(Some(users))
    }

    fn idle_turns<'a>(
        &self,
        thread: &Thread,
        users: &'a [Thread],
    ) -> Result<Vec<(&'a str, String)>> {
        if thread.status.active() {
            return Err(busy());
        }
        let mut turns = Vec::with_capacity(users.len());
        for user in users {
            if user.status.active() {
                return Err(busy());
            }
            crate::threads::queue::ensure_empty(self.db, &user.thread_id).map_err(|_| busy())?;
            turns.push((user.thread_id.as_str(), user.turn_id.clone()));
        }
        Ok(turns)
    }

    fn cleanup_plan(
        &self,
        root: &Checkout,
        thread: &Thread,
        users: &[Thread],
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
        let project = thread.project_id.as_deref().ok_or_else(unavailable)?;
        let folder = checkout::resolve(self, project, Some(&thread.thread_id), true)?;
        if folder != self.managed_path(thread) {
            return Err(unavailable());
        }
        let checkout = checkout::bound(self.db, folder, project, Some(&thread.thread_id))?;
        let scope = CleanupScope {
            owner: &thread.thread_id,
            revision: &thread.turn_id,
            users: &turns,
        };
        Ok(checkout.cleanup(root, base, scope, deadline)?)
    }
}

fn unavailable() -> Error {
    ProjectError::WorktreeUnavailable.into()
}

pub(crate) fn uncertain() -> Error {
    ProjectError::WorktreeUncertain.into()
}
