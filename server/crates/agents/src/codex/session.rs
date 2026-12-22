//! One process handshake, a fresh authority check before each prompt, and
//! separate state for each native conversation. No runtime or pending
//! callback survives a turn.

use super::{
    Event, PROJECT_REPLAY, Peer, Rpc, Task, Thread, id, native_codex, open_thread, turn,
    turn_params,
};
use crate::{Interrupted, Provider};
use anyhow::{Context, Result, bail, ensure};
use lil_code_protocol::Access;
use serde_json::json;
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Default)]
pub(crate) struct Session {
    worker: Option<Worker>,
    chat: Conversation,
}

impl Session {
    /// The process owner fences the account, credential revision, profile,
    /// worktree and permissions. Any error or dropped future invalidates the
    /// connection. Never retry a prompt whose delivery may have succeeded.
    pub(crate) async fn turn(&mut self, io: &mut Peer, task: &Task) -> Result<()> {
        let worker = match &self.worker {
            Some(worker) => worker,
            None => {
                self.chat.claim(task)?;
                let worker = Worker::initialize(io, task).await?;
                self.chat.interrupted = false;
                self.worker.insert(worker)
            }
        };
        worker.begin(io, task, &mut self.chat).await?.turn().await
    }
}

#[derive(Default)]
pub(crate) struct Conversation {
    owner: Option<Weak<Mutex<Registry>>>,
    live: Option<Thread>,
    turns: HashSet<String>,
    interrupted: bool,
}

impl Conversation {
    fn claim(&mut self, task: &Task) -> Result<()> {
        ensure!(!self.interrupted, Interrupted);
        self.interrupted = true;
        let saved = task.session.as_deref();
        ensure!(
            saved.is_none_or(|s| (s == PROJECT_REPLAY) == task.project()),
            "resume_unavailable"
        );
        if let Some(thread) = &self.live {
            ensure!(saved == Some(&thread.id), "resume_unavailable");
        } else if self.owner.is_some() {
            ensure!(saved == Some(PROJECT_REPLAY), "resume_unavailable");
        }
        Ok(())
    }
}

#[derive(PartialEq)]
enum Identity {
    Login(Option<Zeroizing<String>>),
    // Share the existing zeroizing allocation. A fresh Peer must always
    // redact the same key the live process used to authenticate.
    ApiKey(Arc<Zeroizing<String>>),
}

// Keep request and thread IDs unique across all conversations attached to
// this process. The lock is never held while waiting for the transport.
#[derive(Default)]
struct Registry {
    next: Rpc,
    threads: HashSet<String>,
}

pub(crate) struct Worker {
    account: Identity,
    cwd: PathBuf,
    access: Access,
    ids: Arc<Mutex<Registry>>,
}

impl Worker {
    pub(crate) async fn initialize(io: &mut Peer, task: &Task) -> Result<Self> {
        check_peer(io, task)?;
        let rpc = Rpc::default();
        rpc.call(
            io,
            1,
            "initialize",
            json!({
                "clientInfo": {
                    "name": "lil_code",
                    "title": "Lil Code",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": {"experimentalApi": true}
            }),
            None,
        )
        .await?;
        io.send(json!({"method":"initialized","params":{}})).await?;
        Ok(Self {
            account: authenticate(io, task, rpc).await?,
            cwd: task.cwd.clone(),
            access: task.access,
            ids: Arc::default(),
        })
    }

    /// Reserve a disjoint RPC range and pin this conversation to the same
    /// live worker. A restart uses a new Conversation and an explicit resume.
    fn reserve(&self, task: &Task, chat: &mut Conversation) -> Result<Rpc> {
        chat.claim(task)?;
        ensure!(
            task.cwd.as_os_str() == self.cwd.as_os_str() && task.access == self.access,
            "sandbox_unavailable"
        );
        let same_login = match (&self.account, &task.provider) {
            (Identity::ApiKey(existing), Provider::CodexKey(selected)) => existing == selected,
            (Identity::Login(_), Provider::CodexLogin | Provider::CodexProject) => true,
            _ => false,
        };
        ensure!(same_login, "reauth_required");
        let owner = Arc::downgrade(&self.ids);
        if let Some(existing) = &chat.owner {
            ensure!(existing.ptr_eq(&owner), "resume_unavailable");
        }
        let mut registry = self.ids.lock().map_err(|_| Interrupted)?;
        if chat.live.is_none()
            && !task.project()
            && let Some(saved) = &task.session
        {
            // Claim before sending thread/resume. Two callers must never
            // both reconfigure the same saved thread, even transiently.
            ensure!(registry.threads.insert(saved.clone()), "resume_unavailable");
        }
        chat.owner = Some(owner);
        registry.next.reserve()
    }

    /// The caller routes replies by outbound RPC ID. Register the resulting
    /// native thread route before calling turn so even pre-ack items reach
    /// only the runtime that authorized this prompt.
    pub(crate) async fn begin<'a>(
        &self,
        io: &'a mut Peer,
        task: &'a Task,
        chat: &'a mut Conversation,
    ) -> Result<BoundTurn<'a>> {
        let rpc = self.reserve(task, chat)?;
        check_peer(io, task)?;
        if !rpc.first() {
            ensure!(
                self.account == authenticate(io, task, rpc).await?,
                "reauth_required"
            );
        }
        let model = match self.account {
            Identity::Login(_) => Some(native_codex::select_model(io, task, rpc).await?),
            Identity::ApiKey(_) => task.model.clone(),
        };
        let thread = if let Some(live) = &chat.live {
            ensure!(
                model.as_ref().is_none_or(|name| name == &live.model),
                "model_unavailable"
            );
            live.clone()
        } else {
            let thread = open_thread(io, task, model.as_deref(), rpc).await?;
            if task.project() || task.session.is_none() {
                let unique = self
                    .ids
                    .lock()
                    .map_err(|_| Interrupted)?
                    .threads
                    .insert(thread.id.clone());
                ensure!(unique, "sandbox_unavailable");
            }
            thread
        };
        native_codex::verify_thread(io, &thread.id, task, &thread.model, rpc).await?;
        Ok(BoundTurn {
            rpc,
            io,
            task,
            chat,
            thread,
        })
    }
}

pub(crate) struct BoundTurn<'a> {
    rpc: Rpc,
    io: &'a mut Peer,
    task: &'a Task,
    chat: &'a mut Conversation,
    thread: Thread,
}

impl BoundTurn<'_> {
    pub(crate) fn thread_id(&self) -> &str {
        &self.thread.id
    }

    pub(crate) async fn turn(self) -> Result<()> {
        self.run(None).await
    }

    /// Persist the process home alongside the native conversation. Neither
    /// identifier is ever returned in the public conversation or synced.
    pub(crate) async fn run(self, home: Option<&str>) -> Result<()> {
        let saved = if self.task.project() {
            PROJECT_REPLAY.into()
        } else if let Some(home) = home {
            serde_json::to_string(&(home, self.thread_id()))?
        } else {
            self.thread_id().to_owned()
        };
        let Self {
            rpc,
            io,
            task,
            chat,
            thread,
        } = self;
        io.event(Event::Session(saved)).await?;
        let params = turn_params(task, &thread.id, &thread.model);
        let mut early = VecDeque::new();
        let started = rpc
            .call(io, 5, "turn/start", params, Some(&mut early))
            .await?;
        let turn_id = id(&started["turn"]["id"])?;
        ensure!(
            started
                .get("threadId")
                .is_none_or(|v| v == thread.id.as_str())
                && started["turn"]
                    .get("threadId")
                    .is_none_or(|v| v == thread.id.as_str()),
            "Unexpected Codex turn target"
        );
        if !task.project() {
            ensure!(chat.turns.insert(turn_id.into()), "Duplicate Codex turn ID");
        }
        turn::consume(io, task, &thread.id, turn_id, early).await?;
        // The owner rotates project workers after a bounded number of turns.
        // Never resume a dynamic-tool thread or make a completed turn depend
        // on an additional unsubscribe/closed exchange during teardown.
        chat.live = (!task.project()).then_some(thread);
        chat.interrupted = false;
        Ok(())
    }
}

// A Peer owns one runtime and its redaction state. Check it was attached
// to this exact task before sending even configuration or login requests.
fn check_peer(io: &Peer, task: &Task) -> Result<()> {
    let valid = match (&io.provider, &task.provider) {
        (Provider::CodexLogin, Provider::CodexLogin) => task.access == Access::None,
        (Provider::CodexProject, Provider::CodexProject) => task.access != Access::None,
        (Provider::CodexKey(left), Provider::CodexKey(right)) => Arc::ptr_eq(left, right),
        _ => false,
    };
    ensure!(valid && io.access == task.access, "sandbox_unavailable");
    Ok(())
}

// Re-read the effective configuration before each turn. API keys are sent
// only once, after validating ephemeral storage. Subscription credentials
// remain with Codex. Retain only its optional user ID for this worker.
async fn authenticate(io: &mut Peer, task: &Task, rpc: Rpc) -> Result<Identity> {
    let config = rpc
        .call(io, 2, "config/read", json!({"cwd":task.cwd}), None)
        .await?;
    match &task.provider {
        Provider::CodexLogin | Provider::CodexProject => {
            ensure!(
                native_codex::native_configuration_valid(&config),
                "sandbox_unavailable"
            );
        }
        Provider::CodexKey(key) => {
            ensure!(
                native_codex::key_configuration_valid(&config),
                "sandbox_unavailable"
            );
            ensure!(!key.is_empty(), "reauth_required");
            if rpc.first() {
                let login = tokio::time::timeout(
                    Duration::from_secs(15),
                    rpc.call(
                        io,
                        3,
                        "account/login/start",
                        json!({"type":"apiKey","apiKey":key.as_str()}),
                        None,
                    ),
                )
                .await
                .context("timeout")??;
                ensure!(
                    login["type"] == "apiKey",
                    "Unexpected Codex authentication method"
                );
                return Ok(Identity::ApiKey(key.clone()));
            }
        }
        _ => bail!("sandbox_unavailable"),
    }
    let mut result = rpc
        .call(io, 3, "account/read", json!({"refreshToken":false}), None)
        .await?;
    ensure!(result["requiresOpenaiAuth"] == true, "reauth_required");
    match (&task.provider, result["account"]["type"].as_str()) {
        (Provider::CodexLogin | Provider::CodexProject, Some("chatgpt")) => {
            let user = match result["userId"].take() {
                serde_json::Value::Null => None,
                serde_json::Value::String(user) if !user.is_empty() && user.len() <= 256 => {
                    Some(Zeroizing::new(user))
                }
                _ => bail!("reauth_required"),
            };
            Ok(Identity::Login(user))
        }
        (Provider::CodexKey(key), Some("apiKey")) => Ok(Identity::ApiKey(key.clone())),
        _ => bail!("reauth_required"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(value: &str) -> Arc<Zeroizing<String>> {
        Arc::new(Zeroizing::new(value.into()))
    }

    #[test]
    fn live_worker_checks_key_access_and_saved_thread_before_any_rpc() {
        let worker = Worker {
            account: Identity::ApiKey(key("sample")),
            cwd: "empty".into(),
            access: Access::None,
            ids: Arc::default(),
        };
        let mut task = Task {
            prompt: String::new(),
            image_urls: vec![],
            cwd: worker.cwd.clone(),
            access: worker.access,
            session: Some("saved".into()),
            model: None,
            effort: None,
            provider: Provider::CodexKey(key("different")),
        };
        let fresh = |task: &Task| worker.reserve(task, &mut Conversation::default());
        assert!(fresh(&task).is_err());
        task.provider = Provider::CodexKey(key("sample"));
        task.access = Access::Read;
        assert!(fresh(&task).is_err());
        task.access = Access::None;
        assert!(fresh(&task).unwrap().first());
        // Concurrent resume attempts cannot both reconfigure the saved chat.
        assert!(fresh(&task).is_err());
    }
}
