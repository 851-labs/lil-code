//! ACP v1 conversations over dedicated connections or routed OpenCode workers.
//! Each authorized turn has its own Peer. Only matching updates during a
//! session/prompt can reach that turn's sink.

mod google;
mod models;
pub(crate) mod router;
mod rpc;
#[cfg(test)]
mod tests;
mod updates;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail, ensure};
use lil_code_protocol::Access;
use serde_json::{Value, json};

use crate::{Event, Interrupted, Peer, Provider, Task, opencode::OpenCode};
use google::Google;
pub use google::gemini_model;
use models::Selection;
use rpc::Rpc;

/// A provider may opt into specific ACP features. This never grants filesystem
/// or terminal access, and an unknown tool always receives a cancellation.
pub(crate) trait Policy: Sync {
    fn allows_model(&self, model: &str) -> bool;

    fn auth_method(&self) -> Option<&'static str> {
        None
    }

    fn legacy_models(&self) -> bool {
        false
    }

    fn permission(&self, _request: &Value, _cwd: &Path) -> Option<Permission> {
        None
    }

    fn prompt_error(&self, _data: &Value) -> Option<&'static str> {
        None
    }
}

pub(crate) struct Permission {
    pub(crate) preview: Value,
    pub(crate) allow_once: &'static str,
    pub(crate) reject_once: &'static str,
}

/// Thread, account, profile and process ownership are fenced by the caller.
/// Bind the remaining task identity here, retaining only a shared reference
/// to the zeroizing credential. Never retain a prompt, sink or decision.
struct Binding {
    id: String,
    cwd: PathBuf,
    access: Access,
    provider: Provider,
    requested: Option<String>,
    selection: Selection,
    // A warm session cannot move between processes, even with the same key.
    worker: Option<Arc<Handshake>>,
}

fn same_provider(a: &Provider, b: &Provider) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b) && a.redaction_key() == b.redaction_key()
}

impl Binding {
    fn matches(&self, task: &Task, worker: Option<&Worker>) -> bool {
        task.session.as_deref() == Some(self.id.as_str())
            && self.cwd.as_os_str() == task.cwd.as_os_str()
            && self.access == task.access
            && self.requested == task.model
            && same_provider(&self.provider, &task.provider)
            && match (&self.worker, worker) {
                (Some(bound), Some(worker)) => Arc::ptr_eq(bound, &worker.handshake),
                (None, None) => true,
                _ => false,
            }
    }
}

fn check_peer(io: &Peer, task: &Task) -> Result<&'static dyn Policy> {
    ensure!(
        same_provider(&task.provider, &io.provider) && io.access == task.access,
        "sandbox_unavailable"
    );
    ensure!(
        task.effort.is_none() && task.image_urls.is_empty(),
        "unsupported_acp_input"
    );
    let policy: &dyn Policy = match task.provider {
        Provider::OpenCode(_) => &OpenCode,
        Provider::Gemini(_) if task.access == Access::None => &Google::Gemini,
        Provider::Antigravity(_) if task.access == Access::None => &Google::Antigravity,
        _ => bail!("sandbox_unavailable"),
    };
    if let Some(model) = &task.model {
        ensure!(
            policy.allows_model(model) && !task.provider.contains_credential(model),
            "model_unavailable"
        );
    } else {
        ensure!(
            matches!(task.provider, Provider::OpenCode(_)),
            "model_unavailable"
        );
    }
    Ok(policy)
}

// Retain only the negotiated capabilities, never the provider's raw reply.
#[derive(Clone, Copy)]
struct Handshake {
    resume: Option<&'static str>,
    auth: Option<&'static str>,
}

/// A restricted OpenCode process. The router assigns distinct wire IDs
/// to the independent RPC sequences of its conversations.
pub(crate) struct Worker {
    provider: Provider,
    cwd: PathBuf,
    handshake: Arc<Handshake>,
}

impl Worker {
    pub(crate) async fn initialize(io: &mut Peer, task: &Task) -> Result<Self> {
        ensure!(
            matches!(task.provider, Provider::OpenCode(_)) && task.access == Access::None,
            "sandbox_unavailable"
        );
        let key = task.provider.redaction_key();
        ensure!(!key.is_empty() && key.is_ascii(), "reauth_required");
        let policy = check_peer(io, task)?;
        let mut last_id = 0;
        let mut rpc = Rpc {
            io,
            policy,
            last_id: &mut last_id,
        };
        Ok(Self {
            provider: task.provider.clone(),
            cwd: task.cwd.clone(),
            handshake: Arc::new(handshake(&mut rpc).await?),
        })
    }

    pub(crate) async fn turn(
        &self,
        io: &mut Peer,
        task: &Task,
        session: &mut Session,
        home: &str,
    ) -> Result<()> {
        session.run(io, task, Some((self, home))).await
    }
}

#[derive(Default)]
enum State {
    #[default]
    Fresh,
    Ready(Binding),
    Closed,
}

#[derive(Default)]
pub(crate) struct Session {
    state: State,
    last_id: u32,
}

impl Session {
    pub(crate) async fn turn(&mut self, io: &mut Peer, task: &Task) -> Result<()> {
        self.run(io, task, None).await
    }

    async fn run(
        &mut self,
        io: &mut Peer,
        task: &Task,
        shared: Option<(&Worker, &str)>,
    ) -> Result<()> {
        // Even a dropped future leaves this session unusable. An outstanding
        // prompt, withdrawal or partial frame must never reach a later turn.
        let prior = std::mem::replace(&mut self.state, State::Closed);
        let policy = check_peer(io, task)?;
        let worker = shared.map(|(worker, _)| worker);
        if let Some(worker) = worker {
            ensure!(
                task.access == Access::None && task.cwd.as_os_str() == worker.cwd.as_os_str(),
                "sandbox_unavailable"
            );
            ensure!(
                same_provider(&task.provider, &worker.provider),
                "reauth_required"
            );
        }
        let mut rpc = Rpc {
            io,
            policy,
            last_id: &mut self.last_id,
        };
        let binding = match prior {
            State::Fresh => open(&mut rpc, task, worker).await?,
            State::Ready(binding) if binding.matches(task, worker) => binding,
            _ => bail!("resume_unavailable"),
        };
        let saved = match shared {
            Some((_, home)) => serde_json::to_string(&(home, &binding.id))?,
            None => binding.id.clone(),
        };
        rpc.io.event(Event::Session(saved)).await?;
        let result = rpc
            .call(
                "session/prompt",
                json!({
                    "sessionId":binding.id,"prompt":[{"type":"text","text":task.prompt}]
                }),
                Some((&binding, task)),
            )
            .await?;
        match result["stopReason"].as_str() {
            Some("end_turn") => {
                self.state = State::Ready(binding);
                Ok(())
            }
            Some("cancelled") => Err(Interrupted.into()),
            _ => bail!("incomplete_prompt"),
        }
    }
}

async fn handshake(rpc: &mut Rpc<'_>) -> Result<Handshake> {
    let init = rpc
        .call(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientInfo": {"name":"lil-code","version":env!("CARGO_PKG_VERSION")},
                "clientCapabilities": {}
            }),
            None,
        )
        .await?;
    ensure!(init["protocolVersion"] == 1, "unsupported_acp_version");

    let auth = rpc.policy.auth_method();
    if let Some(auth) = auth {
        let advertised = init["authMethods"]
            .as_array()
            .is_some_and(|methods| methods.iter().filter(|m| m["id"] == auth).count() == 1);
        ensure!(advertised, "reauth_required");
    }
    Ok(Handshake {
        resume: resume_method(&init["agentCapabilities"]).ok(),
        auth,
    })
}

async fn open(rpc: &mut Rpc<'_>, task: &Task, worker: Option<&Worker>) -> Result<Binding> {
    let capabilities = match worker {
        Some(worker) => *worker.handshake,
        None => handshake(rpc).await?,
    };
    let mut setup = json!({"cwd":task.cwd, "mcpServers":[]});
    let method = match task.session.as_deref() {
        Some(id) => {
            validate_id(id)?;
            ensure!(!task.provider.contains_credential(id), "invalid_session");
            setup["sessionId"] = json!(id);
            capabilities.resume.context("resume_unavailable")?
        }
        None => "session/new",
    };
    if let Some(auth) = capabilities.auth {
        rpc.call("authenticate", json!({"methodId":auth}), None)
            .await?;
    }
    let state = rpc.call(method, setup, None).await?;
    let id = session_id(task.session.as_deref(), &state)?;
    ensure!(!task.provider.contains_credential(id), "invalid_session");
    let selection = models::select(rpc, id, &state, task.model.as_deref()).await?;
    Ok(Binding {
        id: id.to_owned(),
        cwd: task.cwd.clone(),
        access: task.access,
        provider: task.provider.clone(),
        requested: task.model.clone(),
        selection,
        worker: worker.map(|worker| worker.handshake.clone()),
    })
}

fn validate_id(id: &str) -> Result<()> {
    ensure!(
        !id.trim().is_empty() && id.len() <= 512 && !id.contains(char::is_control),
        "invalid_session"
    );
    Ok(())
}

fn session_id<'a>(saved: Option<&'a str>, state: &'a Value) -> Result<&'a str> {
    let session = match saved {
        Some(saved) => {
            ensure!(
                state.get("sessionId").is_none_or(|id| id == saved),
                "resume_mismatch"
            );
            saved
        }
        None => state["sessionId"].as_str().context("missing_session")?,
    };
    validate_id(session)?;
    Ok(session)
}

fn resume_method(capabilities: &Value) -> Result<&'static str> {
    if capabilities["sessionCapabilities"]["resume"].is_object() {
        Ok("session/resume")
    } else if capabilities["loadSession"] == true {
        Ok("session/load")
    } else {
        bail!("resume_unavailable")
    }
}
