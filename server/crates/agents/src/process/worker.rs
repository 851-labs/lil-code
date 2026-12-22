//! All resources retained by a healthy, idle provider. No sender, runtime,
//! request, approval, partial output or database handle is kept here.

use super::{Adapter, directories, open};
use crate::{
    Peer, Provider, Providers, Runtime, Task, acp, claude, codex, native_codex, peer::Pipes,
};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use tokio::process::Child;

enum Protocol {
    Codex(codex::Session),
    Acp(acp::Session),
}

pub(crate) struct Connection {
    pub(super) child: Child,
    #[cfg(target_os = "macos")]
    pub(super) _group: crate::Group,
    pub(super) _login: Option<native_codex::LoginView>,
}

enum Driver {
    Claude(Box<claude::Session>),
    Lines(Box<Lines>),
}

struct Lines {
    connection: Connection,
    pipes: Option<Pipes>,
    protocol: Protocol,
}

pub(crate) struct Worker {
    driver: Driver,
    cwd: PathBuf,
    remaining: u8,
    // Keep the private home alive until after the process and its login
    // view have been dropped, including timeout and cancellation.
    _scratch: Option<tempfile::TempDir>,
}

impl Worker {
    pub(crate) async fn start(
        providers: &Providers,
        profile: &Path,
        thread: &str,
        task: &mut Task,
    ) -> Result<Self> {
        let (home, scratch) = directories(profile, thread, task)?;
        let driver = match &task.provider {
            Provider::ClaudeLogin | Provider::ClaudeProject => Driver::Claude(Box::new(
                claude::Session::start(providers, task, &home).await?,
            )),
            Provider::Fake => bail!("A test turn cannot open a worker"),
            _ => {
                let adapter = Adapter::for_provider(&task.provider)?;
                let protocol = match adapter {
                    Adapter::Codex => Protocol::Codex(codex::Session::default()),
                    _ => Protocol::Acp(acp::Session::default()),
                };
                Driver::Lines(Box::new(Lines {
                    connection: open(adapter, providers, home, task).await?,
                    pipes: None,
                    protocol,
                }))
            }
        };
        // An isolated Codex project thread is opened for every turn.
        // Rotate these processes earlier to bound retained native state.
        let remaining = if task.project()
            && matches!(
                task.provider,
                Provider::CodexKey(_) | Provider::CodexProject
            ) {
            8
        } else {
            32
        };
        Ok(Self {
            driver,
            cwd: task.cwd.clone(),
            remaining,
            _scratch: scratch,
        })
    }

    pub(crate) fn is_claude(&self) -> bool {
        matches!(self.driver, Driver::Claude(_))
    }

    pub(crate) fn eligible(&mut self) -> bool {
        self.remaining > 0
            && match &mut self.driver {
                Driver::Claude(session) => session.alive(),
                Driver::Lines(lines) => {
                    let Lines {
                        connection, pipes, ..
                    } = lines.as_mut();
                    matches!(connection.child.try_wait(), Ok(None))
                        && pipes.as_mut().is_some_and(Pipes::quiet)
                }
            }
    }

    pub(crate) async fn turn(&mut self, mut task: Task, output: Box<dyn Runtime>) -> Result<()> {
        task.cwd.clone_from(&self.cwd);
        self.remaining = self.remaining.checked_sub(1).context("Worker exhausted")?;
        match &mut self.driver {
            Driver::Claude(session) => session.turn(&task, output).await,
            Driver::Lines(lines) => {
                let Lines {
                    connection,
                    pipes,
                    protocol,
                } = lines.as_mut();
                let mut io = match pipes.take() {
                    Some(stream) => stream.attach(output, &task),
                    None => Peer::connect(&mut connection.child, output, &task)?,
                };
                match protocol {
                    Protocol::Codex(session) => session.turn(&mut io, &task).await?,
                    Protocol::Acp(session) => session.turn(&mut io, &task).await?,
                }
                io.finish()?;
                *pipes = Some(io.detach());
                Ok(())
            }
        }
    }
}
