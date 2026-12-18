//! List and remove idle worktrees owned by this device. Revalidate the
//! shared checkout, Git metadata and files for every removal request.
use crate::{
    Change,
    commit::HostWrite,
    error::{Error, Result},
    projects::checkout,
    threads::busy,
};
use lil_code_projects::{Checkout, Cleanup, CleanupScope, Error as ProjectError};
use lil_code_protocol::{
    Ack, Location, ManagedList, ManagedQuery, ManagedTree, RemoveTree, Thread,
};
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
                    Ok(plan) => ("clean", Some(plan.expected_state().to_owned())),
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

    pub(crate) fn remove_tree(&self, request: RemoveTree, write: HostWrite<'_>) -> Result<Ack> {
        let root = checkout::trusted(self, &request.project_id, None, false)?;
        let thread: Thread = self.db.get("thread", &request.thread_id)?;
        if thread.project_id != request.project_id || thread.owner_id != self.db.id() {
            return Err(Error::forbidden());
        }
        let deadline = Instant::now() + CLEANUP_TIMEOUT;
        let users = self.affected(&thread)?;
        let plan = self.cleanup_plan(&root, &thread, &users, deadline)?;
        // Recheck authority and overlapping writers while Git's HEAD and
        // index are reserved against a concurrent checkout or commit.
        let reserved = plan.reserve(&request.expected_state)?;
        let authorized =
            checkout::trusted(self, &thread.project_id, Some(&thread.thread_id), true)?;
        write.apply(Some(Change::Project(request.project_id)), || {
            reserved.remove(&authorized)?;
            // Clear every shared binding together. Keep this commit separate
            // from the receipt so a lost confirmation cannot restore paths.
            self.clear_bindings(&users)
                .map_err(|_| ProjectError::WorktreeUncertain)?;
            Ok(Ack { ok: true })
        })
    }

    fn clear_bindings(&self, users: &[String]) -> Result<()> {
        let tx = self.db.transaction()?;
        for id in users {
            self.db.forget_checkout(id)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn managed_path(&self, thread: &Thread) -> PathBuf {
        self.db.profile().join("worktrees").join(&thread.thread_id)
    }

    // A child or fork can share the owner's worktree. Include every user
    // in the preview so adding one invalidates an old removal request.
    fn affected(&self, thread: &Thread) -> Result<Vec<String>> {
        self.db.checkout_users(&self.managed_path(thread))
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
        root: &Checkout,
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
        let folder = checkout::resolve(self, &thread.project_id, Some(&thread.thread_id), true)?;
        if folder != self.managed_path(thread) {
            return Err(unavailable());
        }
        let checkout =
            checkout::bound(self.db, folder, &thread.project_id, Some(&thread.thread_id))?;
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
