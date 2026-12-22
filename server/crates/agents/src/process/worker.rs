//! All resources retained by a healthy, idle provider. No sender, runtime,
//! request, approval, partial output or database handle is kept here.

use super::{Adapter, directories, open};
use crate::{Peer, Provider, Providers, Runtime, Task, acp, claude, native_codex, peer::Pipes};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use tokio::process::Child;

pub(crate) struct Connection {
    pub(crate) child: Child,
    #[cfg(target_os = "macos")]
    pub(super) _group: crate::Group,
    pub(super) _login: Option<native_codex::LoginView>,
}

enum Driver {
    Claude(Box<claude::Session>),
    Acp(Box<Acp>),
}

struct Acp {
    connection: Connection,
    pipes: Option<Pipes>,
    protocol: acp::Session,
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
            Provider::OpenCode(_) | Provider::Gemini(_) | Provider::Antigravity(_) => {
                let adapter = Adapter::for_provider(&task.provider)?;
                Driver::Acp(Box::new(Acp {
                    connection: open(adapter, providers, home, task).await?,
                    pipes: None,
                    protocol: acp::Session::default(),
                }))
            }
            _ => bail!("Not a dedicated agent"),
        };
        Ok(Self {
            driver,
            cwd: task.cwd.clone(),
            remaining: 32,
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
                Driver::Acp(lines) => {
                    let Acp {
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
            Driver::Acp(lines) => {
                let Acp {
                    connection,
                    pipes,
                    protocol,
                } = lines.as_mut();
                let mut io = match pipes.take() {
                    Some(stream) => stream.attach(output, &task),
                    None => Peer::connect(&mut connection.child, output, &task)?,
                };
                protocol.turn(&mut io, &task).await?;
                io.finish()?;
                *pipes = Some(io.detach());
                Ok(())
            }
        }
    }
}
