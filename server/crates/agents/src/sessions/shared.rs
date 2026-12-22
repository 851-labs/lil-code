//! A group is one restricted provider process. The session cache owns its idle
//! lifetime. The index only keeps weak references, so dropping the last chat
//! also releases the login view, pipes and sandbox.
#[cfg(test)]
mod tests;
mod worker;

use super::{Footprint, Identity, Scope, footprint};

use crate::{Interrupted, Provider, Runtime, Task};
use anyhow::{Context, Result, ensure};
use lil_code_protocol::Access;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, Weak},
};
use tokio::sync::{Mutex as AsyncMutex, OnceCell};
use worker::{Conversation, Running};

const CHATS: usize = 4;
const TURNS: usize = 32;
const PROJECT_TURNS: usize = 8;

type Process = Arc<OnceCell<Running>>;
type Chat = Arc<AsyncMutex<Conversation>>;

#[derive(Default)]
pub(super) struct Groups(Mutex<Vec<Weak<Group>>>);

pub(super) struct Group {
    identity: Arc<Identity>,
    pub(super) footprint: Footprint,
    home: String,
    // A reopened home may have other dormant members. Only admit
    // conversations that were saved there, including after another restart.
    restored: bool,
    members: Mutex<Members>,
}

struct Members {
    chats: HashMap<String, Member>,
    turns: usize,
    active: usize,
    process: Option<Process>,
}

struct Member {
    chat: Chat,
    // A thread may still be present in its earlier, differently scoped
    // worker. Only the group that accepted this turn owns its outcome.
    last_turn: String,
}

fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

impl Groups {
    pub(super) fn retire(&self, only: Option<(&str, &str)>) {
        let mut release = Vec::new();
        for group in lock(&self.0).iter().filter_map(Weak::upgrade) {
            let mut m = lock(&group.members);
            if only.is_none_or(|(thread, turn)| {
                m.chats
                    .get(thread)
                    .is_some_and(|member| member.last_turn == turn)
            }) {
                release.extend(m.process.take());
            }
        }
    }

    /// Group selection and membership are atomic. The only async locks are
    /// process startup and a single chat's conversation. No I/O under this lock.
    pub(super) fn admit(
        &self,
        identity: Arc<Identity>,
        thread: &str,
        turn: &str,
        task: &mut Task,
    ) -> Result<Claim> {
        let saved = saved_home(task)?;
        // This conversation may once have hosted other durable chats.
        // Project workers always use a separate directory or a scratch home.
        let mut vacant = saved.is_some()
            || task.project()
            || !identity
                .profile
                .join(if task.provider.native() {
                    "native-workers"
                } else {
                    "workers"
                })
                .join(thread)
                .try_exists()?;
        // Process teardown may include filesystem cleanup. Hold the
        // retired references until after the index guard is dropped.
        let mut release = Vec::new();
        let mut groups = lock(&self.0);
        groups.retain(|g| g.strong_count() != 0);
        let mut choice = None;

        let limit = if task.project() { PROJECT_TURNS } else { TURNS };
        for group in groups.iter().filter_map(Weak::upgrade) {
            let mut m = lock(&group.members);
            // Only a no-access worker can own the saved conversation. Its
            // first member may now be working in a project under the same ID.
            if saved
                .as_ref()
                .is_some_and(|home| home != &group.home || group.identity.access != Access::None)
            {
                continue;
            }
            if saved.is_none() && identity != group.identity {
                // A different account or permission has its own turn budget.
                // Only an explicit restore can require its old home to drain.
                vacant &= group.home != thread;
                continue;
            }
            let dead = m
                .process
                .as_ref()
                .is_none_or(|cell| cell.get().is_some_and(|live| !live.alive()));
            if dead || m.turns >= limit || identity != group.identity {
                release.extend(m.process.take());
                // A saved conversation must use the same home.
                // Let outstanding claims drain before reopening it.
                ensure!(saved.is_none() || m.active == 0, "busy");
                vacant &= group.home != thread || m.active == 0;
                continue;
            }
            // Project turns open fresh native threads. A change in access
            // discards the saved chat and must not disturb another caller.
            vacant &= group.home != thread;
            let member = m.chats.contains_key(thread);
            if member && task.session.is_none() {
                continue;
            }
            if member || saved.is_some() {
                choice = Some(group.clone());
                break;
            }
            if choice.is_none() && !group.restored && m.chats.len() < CHATS {
                choice = Some(group.clone());
            }
        }
        let group = choice.unwrap_or_else(|| {
            let group = Arc::new(Group {
                identity,
                footprint: footprint(&task.provider),
                restored: saved.is_some(),
                home: saved.unwrap_or_else(|| {
                    if vacant {
                        thread.to_owned()
                    } else {
                        crate::uid()
                    }
                }),
                members: Mutex::new(Members {
                    chats: HashMap::new(),
                    turns: 0,
                    active: 0,
                    process: Some(Arc::default()),
                }),
            });
            groups.push(Arc::downgrade(&group));
            group
        });
        let mut m = lock(&group.members);
        let process = m.process.clone().ok_or(Interrupted)?;
        ensure!(
            m.chats.len() < CHATS || m.chats.contains_key(thread),
            "resume_unavailable"
        );
        let chat = m
            .chats
            .entry(thread.to_owned())
            .and_modify(|member| turn.clone_into(&mut member.last_turn))
            .or_insert_with(|| Member {
                chat: Arc::new(AsyncMutex::new(Conversation::new(task))),
                last_turn: turn.to_owned(),
            })
            .chat
            .clone();
        m.active += 1;
        m.turns += 1;
        drop(m);
        Ok(Claim {
            group,
            process: Some(process),
            chat,
            complete: false,
        })
    }
}

/// Only the local encrypted session store supplies these two values.
/// Validate the home as an ID before it can be joined to the profile.
fn saved_home(task: &mut Task) -> Result<Option<String>> {
    if task.project() || task.session.is_none() {
        return Ok(None);
    }
    let saved = task.session.take().ok_or(Interrupted)?;
    let (home, id): (String, String) =
        serde_json::from_str(&saved).context("resume_unavailable")?;
    let max_id = match task.provider {
        Provider::OpenCode(_) => 512,
        _ => 256,
    };
    ensure!(
        uuid::Uuid::parse_str(&home).is_ok_and(|u| u.to_string() == home)
            && !id.is_empty()
            && id.len() <= max_id
            && !id.chars().any(char::is_control)
            && !task.provider.contains_credential(&id),
        "resume_unavailable"
    );
    task.session = Some(id);
    Ok(Some(home))
}

pub(super) struct Claim {
    group: Arc<Group>,
    process: Option<Process>,
    chat: Chat,
    complete: bool,
}

impl Drop for Claim {
    fn drop(&mut self) {
        // Release our claim before another admission can observe zero active
        // borrowers. An idle session remains owned by the member table.
        self.process.take();
        let mut members = lock(&self.group.members);
        members.active -= 1;
        if !self.complete {
            // Stop accepting new turns. Siblings keep their own strong
            // process references until they finish or the router fails.
            let release = members.process.take();
            drop(members);
            drop(release);
        }
    }
}

impl Claim {
    pub(super) async fn turn(
        mut self,
        scope: &Scope<'_>,
        mut task: Task,
        output: Box<dyn Runtime>,
    ) -> Result<Arc<Group>> {
        let live = self
            .process
            .as_ref()
            .ok_or(Interrupted)?
            .get_or_try_init(|| Running::start(scope, &self.group.home, &mut task))
            .await?;
        task.cwd.clone_from(&live.cwd);
        let mut chat = self.chat.try_lock().map_err(|_| Interrupted)?;
        live.turn(
            &scope.thread.thread_id,
            &self.group.home,
            &mut chat,
            &task,
            output,
        )
        .await?;
        self.complete = true;
        Ok(self.group.clone())
    }
}
