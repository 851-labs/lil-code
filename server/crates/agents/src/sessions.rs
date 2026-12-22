//! A registration belongs to one runtime. Look up by thread, then check
//! every grant, binary and private home before lending the process again.

mod shared;

use crate::{Outcome, Provider, Providers, Runtime, Task, process::Worker};
use lil_code_protocol::{Access, ReasoningEffort, Thread};
use lil_code_sessions::{Footprint, Lease, Limits, Manager, Refusal};
use std::{
    fs,
    mem::{Discriminant, discriminant},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

/// The execution owner's current authorization for one committed turn.
pub struct Scope<'a> {
    /// Configuration owned by this running server.
    pub providers: &'a Providers,
    /// Locked profile on the local execution host.
    pub profile: &'a Path,
    /// Conversation at admission, including the selected account and access.
    pub thread: &'a Thread,
    /// Authenticated caller, including the identity of a paired controller.
    pub caller: &'a str,
    /// Resolved checkout, empty for a conversation without file access.
    pub folder: &'a Path,
}

/// Active turns have their own runtime limit. Idle workers share one
/// profile-wide budget, including across accounts and provider types.
pub struct Sessions {
    cache: Manager<String, Box<Idle>>,
    groups: shared::Groups,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            cache: Manager::new(Limits {
                total: 16,
                idle: 4,
                idle_mib: 1024,
                reclaim_after: Duration::from_secs(2),
                timeout: Duration::from_secs(60),
            }),
            groups: shared::Groups::default(),
        }
    }
}

// Approximate per-process cost from the installed CLI replays. This is a
// cache policy. Actual RSS depends on the CLI and conversation.
fn footprint(provider: &Provider) -> Footprint {
    Footprint::new(match provider {
        Provider::CodexKey(_) | Provider::CodexLogin | Provider::CodexProject => 256,
        Provider::ClaudeLogin | Provider::ClaudeProject => 160,
        Provider::OpenCode(_) => 512,
        Provider::Gemini(_) | Provider::Antigravity(_) => 320,
        Provider::Fake => 1,
    })
}

impl Sessions {
    /// Reserve before preparing history. A cold Claude process needs replay.
    /// A live process already owns the messages completed on its stream.
    pub fn reserve<'a>(
        &'a self,
        scope: Scope<'a>,
        provider: &Provider,
        resume: bool,
    ) -> Result<Reservation<'a>, Outcome> {
        let mut lease =
            self.cache
                .reserve(scope.thread.thread_id.clone())
                .map_err(|err| match err {
                    Refusal::Closed => Outcome::Interrupted,
                    Refusal::Full | Refusal::Busy => Outcome::Failed("busy"),
                })?;
        let identity = Identity::new(&scope, provider).map(Arc::new);
        let idle = lease.take().filter(|cached| {
            resume
                && match cached.as_ref() {
                    Idle::Dedicated(auth, _) => Some(auth) == identity.as_ref(),
                    // The group checks all members against the authority at admission.
                    Idle::Shared(_) => true,
                }
        });
        let ready = idle.and_then(|cached| match *cached {
            Idle::Dedicated(auth, mut worker) => {
                worker.eligible().then_some(Idle::Dedicated(auth, worker))
            }
            Idle::Shared(group) => Some(Idle::Shared(group)),
        });
        Ok(Reservation {
            lease,
            scope,
            identity,
            ready,
            groups: &self.groups,
        })
    }

    /// Drop all idle capabilities on account, grant or device changes.
    pub fn invalidate(&self) {
        self.groups.retire(None);
        self.cache.invalidate();
    }

    /// Discard state if the committed outcome differed from a worker's reply.
    pub fn retire(&self, thread: &str, turn: &str) {
        self.groups.retire(Some((thread, turn)));
        self.cache.retire(&thread.to_owned());
    }

    /// Stop admission before shutting down the embedding service.
    pub fn close(&self) {
        self.groups.retire(None);
        self.cache.close();
    }
}

enum Idle {
    Dedicated(Arc<Identity>, Worker),
    Shared(Arc<shared::Group>),
}

/// An exclusive slot. Cancellation drops its worker and all pending callbacks.
pub struct Reservation<'a> {
    lease: Lease<'a, String, Box<Idle>>,
    scope: Scope<'a>,
    identity: Option<Arc<Identity>>,
    ready: Option<Idle>,
    groups: &'a shared::Groups,
}

impl Reservation<'_> {
    /// A warm Claude stream accepts just the new user message. Codex project
    /// turns continue to receive fresh ephemeral threads with approved history.
    pub fn continues_claude(&self) -> bool {
        matches!(&self.ready, Some(Idle::Dedicated(_, worker)) if worker.is_claude())
    }

    /// Run the authorized turn once. Cache only a healthy worker whose
    /// identity is still current. Never retry a prompt on transport failure.
    pub async fn run(self, mut task: Task, output: impl Runtime + 'static) -> Outcome {
        let Self {
            lease,
            scope,
            identity,
            ready,
            groups,
        } = self;
        let provider = &task.provider;
        let Some(identity) = identity else {
            if matches!(provider, Provider::CodexLogin | Provider::CodexProject) {
                return Outcome::Failed("reauth_required");
            }
            return crate::run(
                scope.providers,
                scope.profile,
                &scope.thread.thread_id,
                task,
                output,
            )
            .await;
        };
        if !provider.native()
            && (provider.redaction_key().is_empty() || !provider.redaction_key().is_ascii())
        {
            return Outcome::Failed("reauth_required");
        }
        if task.access != identity.access
            || task.model != identity.model
            || task.effort != identity.effort
            || discriminant(provider) != identity.kind
            || (ready.is_some() && task.session.is_none())
        {
            return Outcome::Interrupted;
        }
        if matches!(
            provider,
            Provider::CodexKey(_) | Provider::CodexLogin | Provider::CodexProject
        ) || (matches!(provider, Provider::OpenCode(_))
            && identity.project.is_none()
            && identity.access == Access::None)
        {
            // Keep this chat's idle reference until admission has pinned the
            // same process. A cancelled admission cannot retain a new worker.
            let claim = groups.admit(
                identity,
                &scope.thread.thread_id,
                &scope.thread.turn_id,
                &mut task,
            );
            drop(ready);
            let claim = match claim {
                Ok(claim) => claim,
                Err(err) => return Outcome::provider_error(err),
            };
            return match claim.turn(&scope, task, Box::new(output)).await {
                Ok(group) => {
                    let memory = group.footprint.clone();
                    lease.park(Box::new(Idle::Shared(group)), memory);
                    Outcome::Completed
                }
                Err(err) => Outcome::provider_error(err),
            };
        }
        let mut worker = match ready {
            Some(Idle::Dedicated(_, worker)) => worker,
            Some(Idle::Shared(_)) => return Outcome::Interrupted,
            None => match Worker::start(
                scope.providers,
                scope.profile,
                &scope.thread.thread_id,
                &mut task,
            )
            .await
            {
                Ok(worker) => worker,
                Err(error) => return Outcome::provider_error(error),
            },
        };
        let memory = footprint(&task.provider);
        match worker.turn(task, Box::new(output)).await {
            Ok(()) => {
                if worker.eligible() {
                    lease.park(Box::new(Idle::Dedicated(identity, worker)), memory);
                }
                Outcome::Completed
            }
            Err(error) => Outcome::provider_error(error),
        }
    }
}

// Metadata only. Never open a native credential to decide whether to reuse a
// process. CLI-specific sign-in and session checks still run on every turn.
#[derive(PartialEq)]
struct FileIdentity {
    device: u64,
    inode: u64,
    change: (i64, i64),
    size: u64,
}

impl FileIdentity {
    fn read(file: &Path) -> Option<Self> {
        let info = fs::metadata(file).ok()?;
        info.is_file().then(|| Self {
            device: info.dev(),
            inode: info.ino(),
            change: (info.ctime(), info.ctime_nsec()),
            size: info.len(),
        })
    }
}

#[derive(PartialEq)]
struct Identity {
    profile: PathBuf,
    owner: String,
    account: String,
    caller: String,
    project: Option<String>,
    folder: PathBuf,
    model: Option<String>,
    effort: Option<ReasoningEffort>,
    access: Access,
    kind: Discriminant<Provider>,
    image: FileIdentity,
    network: bool,
    login: Option<FileIdentity>,
}

impl Identity {
    fn new(scope: &Scope<'_>, provider: &Provider) -> Option<Self> {
        let p = scope.providers;
        let t = scope.thread;
        let exe = match provider {
            Provider::Fake => return None,
            // A direct checkout grant belongs only to the active turn.
            Provider::OpenCode(_) if t.access != Access::None => return None,
            Provider::CodexKey(_) | Provider::CodexLogin | Provider::CodexProject => {
                p.codex.as_deref()?
            }
            Provider::ClaudeLogin | Provider::ClaudeProject => p.claude.as_deref()?,
            Provider::OpenCode(_) => p.opencode.as_deref()?,
            Provider::Gemini(_) => p.gemini.as_deref()?,
            Provider::Antigravity(_) => p.antigravity.as_deref()?,
        };
        let login = match provider {
            Provider::CodexLogin | Provider::CodexProject => Some(FileIdentity::read(
                &std::env::home_dir()?.join(".codex/auth.json"),
            )?),
            #[cfg(target_os = "linux")]
            Provider::ClaudeLogin | Provider::ClaudeProject if p.network => {
                Some(FileIdentity::read(
                    &std::env::home_dir()?.join(".local/share/lil-code/claude/.credentials.json"),
                )?)
            }
            _ => None,
        };
        Some(Self {
            profile: scope.profile.to_owned(),
            owner: t.owner_id.clone(),
            account: t.account_id.clone()?,
            caller: scope.caller.to_owned(),
            folder: scope.folder.to_owned(),
            project: t.project_id.clone(),
            access: t.access,
            kind: discriminant(provider),
            network: p.network,
            model: t.model.clone(),
            effort: t.effort,
            image: FileIdentity::read(exe)?,
            login,
        })
    }
}
