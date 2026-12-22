//! A group is one restricted Codex process. The session cache owns its idle
//! lifetime. The index only keeps weak references, so dropping the last chat
//! also releases the login view, pipes and sandbox.
#[cfg(test)]
mod tests;

use super::{Identity, Scope};
use crate::{
    Event, Interrupted, Runtime, Task,
    codex::{
        router::Router,
        session::{Conversation, Worker},
    },
    peer::Pipes,
    process::{self, Adapter, Connection},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, Weak},
};
use tokio::{
    io::BufReader,
    sync::{Mutex as AsyncMutex, OnceCell},
};

const CHATS: usize = 4;
const TURNS: usize = 32;
const PROJECT_TURNS: usize = 8;

type Process = Arc<OnceCell<Running>>;
type Chat = Arc<AsyncMutex<Conversation>>;

#[derive(Default)]
pub(super) struct Groups(Mutex<Vec<Weak<Group>>>);

pub(super) struct Group {
    identity: Arc<Identity>,
    home: String,
    // A reopened home may have other dormant members. Only admit
    // conversations that were saved there, including after another restart.
    restored: bool,
    members: Mutex<Members>,
}

struct Members {
    chats: HashMap<String, Chat>,
    turns: usize,
    active: usize,
    process: Option<Process>,
}

fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

impl Groups {
    pub(super) fn retire(&self, only: Option<&str>) {
        let mut release = Vec::new();
        for group in lock(&self.0).iter().filter_map(Weak::upgrade) {
            let mut m = lock(&group.members);
            if only.is_none_or(|id| m.chats.contains_key(id)) {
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
            if saved.as_ref().is_some_and(|home| {
                home != &group.home || group.identity.access != lil_code_protocol::Access::None
            }) {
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
                .is_none_or(|cell| cell.get().is_some_and(|live| !live.router.alive()));
            if dead || m.turns >= limit || identity != group.identity {
                release.extend(m.process.take());
                // A saved Codex conversation must use the same home.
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
        let chat = m.chats.entry(thread.to_owned()).or_default().clone();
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
    ensure!(
        uuid::Uuid::parse_str(&home).is_ok_and(|u| u.to_string() == home)
            && !id.is_empty()
            && id.len() <= 256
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
        let endpoint = live.router.route()?;
        let binding = endpoint.binding();
        let mut peer = Pipes::Routed(endpoint).attach(output, &task);
        let turn = live.protocol.begin(&mut peer, &task, &mut chat).await?;
        binding.bind(turn.thread_id())?;
        turn.run(Some(&self.group.home)).await?;
        peer.finish()?;
        binding.finish();
        self.complete = true;
        Ok(self.group.clone())
    }
}

struct Running {
    router: Router,
    protocol: Worker,
    cwd: PathBuf,
    _connection: Connection,
    _scratch: Option<tempfile::TempDir>,
}

struct Handshake;

impl Runtime for Handshake {
    fn emit(&mut self, _: Event) -> Result<()> {
        bail!("Unexpected Codex output before a conversation was selected")
    }
}

impl Running {
    async fn start(scope: &Scope<'_>, home_id: &str, task: &mut Task) -> Result<Self> {
        let (home, scratch) = process::directories(scope.profile, home_id, task)?;
        let mut connection = process::open(Adapter::Codex, scope.providers, home, task).await?;
        let child = &mut connection.child;
        let router = Router::new(
            child.stdin.take().context("Missing Codex stdin")?,
            BufReader::new(child.stdout.take().context("Missing Codex stdout")?),
        );
        let route = router.route()?;
        let binding = route.binding();
        let mut io = Pipes::Routed(route).attach(Box::new(Handshake), task);
        let protocol = Worker::initialize(&mut io, task).await?;
        binding.finish();
        Ok(Self {
            router,
            protocol,
            cwd: task.cwd.clone(),
            _connection: connection,
            _scratch: scratch,
        })
    }
}
