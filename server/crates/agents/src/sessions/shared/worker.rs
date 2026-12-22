//! The group owns one connection. Only its protocol driver can attach a
//! per-turn output to a conversation on that connection.

use super::Scope;
use crate::{
    Event, Provider, Runtime, Task, acp, codex,
    peer::Pipes,
    process::{self, Adapter, Connection},
};
use anyhow::{Context, Result, bail};
use lil_code_protocol::Access;
use std::path::PathBuf;
use tokio::io::BufReader;

pub(super) enum Conversation {
    Codex(codex::session::Conversation),
    OpenCode(acp::Session),
}

impl Conversation {
    pub(super) fn new(task: &Task) -> Self {
        match task.provider {
            Provider::OpenCode(_) => Self::OpenCode(acp::Session::default()),
            _ => Self::Codex(codex::session::Conversation::default()),
        }
    }
}

enum Driver {
    Codex(codex::router::Router, codex::session::Worker),
    OpenCode(acp::router::Router, acp::Worker),
}

pub(super) struct Running {
    driver: Driver,
    pub(super) cwd: PathBuf,
    _connection: Connection,
    _scratch: Option<tempfile::TempDir>,
}

struct Handshake;

impl Runtime for Handshake {
    fn emit(&mut self, _: Event) -> Result<()> {
        bail!("Unexpected output before a conversation was selected")
    }
}

impl Running {
    pub(super) async fn start(scope: &Scope<'_>, home_id: &str, task: &mut Task) -> Result<Self> {
        let adapter = match task.provider {
            Provider::CodexKey(_) | Provider::CodexLogin | Provider::CodexProject => Adapter::Codex,
            Provider::OpenCode(_)
                if scope.thread.project_id.is_none() && task.access == Access::None =>
            {
                Adapter::OpenCode
            }
            _ => bail!("sandbox_unavailable"),
        };
        let (home, scratch) = process::directories(scope.profile, home_id, task)?;
        let mut connection = process::open(adapter, scope.providers, home, task).await?;
        let child = &mut connection.child;
        let input = child.stdin.take().context("Missing worker stdin")?;
        let reader = BufReader::new(child.stdout.take().context("Missing worker stdout")?);
        let driver = match adapter {
            Adapter::OpenCode => {
                let router = acp::router::Router::new(input, reader);
                let route = router.route("", None)?;
                let mut io = Pipes::Acp(route).attach(Box::new(Handshake), task);
                let worker = acp::Worker::initialize(&mut io, task).await?;
                Driver::OpenCode(router, worker)
            }
            Adapter::Codex => {
                let router = codex::router::Router::new(input, reader);
                let route = router.route()?;
                let binding = route.binding();
                let mut io = Pipes::Codex(route).attach(Box::new(Handshake), task);
                let worker = codex::session::Worker::initialize(&mut io, task).await?;
                binding.finish();
                Driver::Codex(router, worker)
            }
            _ => bail!("sandbox_unavailable"),
        };
        Ok(Self {
            driver,
            cwd: task.cwd.clone(),
            _connection: connection,
            _scratch: scratch,
        })
    }

    pub(super) fn alive(&self) -> bool {
        match &self.driver {
            Driver::Codex(router, _) => router.alive(),
            Driver::OpenCode(router, _) => router.alive(),
        }
    }

    pub(super) async fn turn(
        &self,
        thread: &str,
        home: &str,
        chat: &mut Conversation,
        task: &Task,
        output: Box<dyn Runtime>,
    ) -> Result<()> {
        match (&self.driver, chat) {
            (Driver::Codex(router, worker), Conversation::Codex(chat)) => {
                let endpoint = router.route()?;
                let binding = endpoint.binding();
                let mut peer = Pipes::Codex(endpoint).attach(output, task);
                let turn = worker.begin(&mut peer, task, chat).await?;
                binding.bind(turn.thread_id())?;
                turn.run(Some(home)).await?;
                peer.finish()?;
                binding.finish();
            }
            (Driver::OpenCode(router, worker), Conversation::OpenCode(chat)) => {
                let route = router.route(thread, task.session.as_deref())?;
                let mut peer = Pipes::Acp(route).attach(output, task);
                worker.turn(&mut peer, task, chat, home).await?;
                peer.finish()?;
            }
            _ => bail!("resume_unavailable"),
        }
        Ok(())
    }
}
