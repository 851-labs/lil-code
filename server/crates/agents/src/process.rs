//! Resolve private worker paths and run a provider under its sandbox.
//! Keep the login view, child and process group in scope until the adapter
//! returns or the supervisor drops this future.

use super::{Peer, Provider, Providers, Runtime, Task, claude, codex, native_codex, opencode};
use crate::sandbox::{self, Checkout, Launch, Network};
use anyhow::{Context, Result, bail, ensure};
use lil_code_protocol::Access;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::process::{Child, Command};

pub(super) async fn run(
    providers: &Providers,
    profile: &Path,
    thread_id: &str,
    mut task: Task,
    output: Box<dyn Runtime>,
) -> Result<()> {
    let (home, _scratch) = directories(profile, thread_id, &mut task)?;
    let adapter = match &task.provider {
        Provider::ClaudeLogin | Provider::ClaudeProject => {
            return claude::run(providers, task, output, &home).await;
        }
        Provider::CodexKey(_) | Provider::CodexLogin | Provider::CodexProject => Adapter::Codex,
        Provider::OpenCode(_) => Adapter::OpenCode,
        Provider::Fake => bail!("A test turn cannot launch a provider process"),
    };
    let (mut cmd, _login) = adapter.command(providers, home, &task).await?;
    match &task.provider {
        Provider::OpenCode(key) => opencode::configure(&mut cmd, task.access, key),
        Provider::CodexKey(_) => native_codex::restrict(&mut cmd),
        _ => {}
    }
    let mut child = spawn(cmd)?;
    #[cfg(target_os = "macos")]
    let _group = super::Group::watch(child.id().context("Missing worker process")?)
        .context("sandbox_unavailable")?;
    let mut io = Peer::connect(&mut child, output, &task)?;
    match adapter {
        Adapter::Codex => codex::run(&mut io, &task).await?,
        Adapter::OpenCode => opencode::run(&mut io, &task).await?,
    }
    io.finish()
}

fn directories(
    profile: &Path,
    thread_id: &str,
    task: &mut Task,
) -> Result<(PathBuf, Option<tempfile::TempDir>)> {
    // This ID names a private home. Never accept path components in its place.
    ensure!(
        uuid::Uuid::parse_str(thread_id)?.to_string() == thread_id,
        "Invalid thread ID"
    );
    let native = task.provider.native();
    if native {
        let project = matches!(
            task.provider,
            Provider::CodexProject | Provider::ClaudeProject
        );
        ensure!(
            project == (task.access != Access::None),
            "sandbox_unavailable"
        );
    }
    // Subscription project turns replay approved history instead of resuming
    // a provider session. Discard all of their private files between turns.
    if native && task.project() {
        let scratch = native_codex::probe_dir(profile).context("sandbox_unavailable")?;
        task.cwd = scratch.path().join("empty");
        native_codex::directory(&task.cwd).context("sandbox_unavailable")?;
        return Ok((scratch.path().join("home"), Some(scratch)));
    }
    let root = profile.join(if native { "native-workers" } else { "workers" });
    let thread = root.join(thread_id);
    for dir in [&root, &thread] {
        native_codex::directory(dir).context("sandbox_unavailable")?;
    }
    // A provider with direct checkout access may leave state in its home.
    // Never make those files visible to a less privileged turn.
    let private = if native {
        thread
    } else {
        let dir = thread.join(match task.access {
            Access::None => "none",
            Access::Read => "read",
            Access::Edit => "edit",
        });
        native_codex::directory(&dir).context("sandbox_unavailable")?;
        dir
    };
    let home = private.join("home");
    native_codex::directory(&home).context("sandbox_unavailable")?;
    if !matches!(task.provider, Provider::OpenCode(_)) || task.access == Access::None {
        let empty = private.join("empty");
        native_codex::directory(&empty).context("sandbox_unavailable")?;
        ensure!(empty.read_dir()?.next().is_none(), "sandbox_unavailable");
        task.cwd = empty;
    }
    Ok((home, None))
}

enum Adapter {
    Codex,
    OpenCode,
}

impl Adapter {
    async fn command(
        &self,
        providers: &Providers,
        home: PathBuf,
        task: &Task,
    ) -> Result<(Command, Option<native_codex::LoginView>)> {
        let checkout = if task.writable_checkout() {
            Checkout::Edit
        } else {
            Checkout::ReadOnly
        };
        let network = if providers.network {
            Network::Enabled
        } else {
            Network::Offline
        };
        let (path, launch) = match self {
            Self::Codex => (
                providers.codex.as_deref().context("No Codex")?,
                Launch::Codex { checkout, network },
            ),
            Self::OpenCode => (
                providers.opencode.as_deref().context("No OpenCode")?,
                Launch::OpenCode { checkout, network },
            ),
        };
        let path = path.to_owned();
        let cwd = task.cwd.clone();
        let native_login = task.provider.native();
        // Only a read-only Codex session may enter the separate native launcher.
        if native_login {
            ensure!(
                matches!(self, Self::Codex)
                    && !task.writable_checkout()
                    && matches!(task.provider, Provider::CodexLogin | Provider::CodexProject),
                "sandbox_unavailable"
            );
        }
        tokio::task::spawn_blocking(move || {
            if native_login {
                let guard = native_codex::LoginView::for_home(&home)?;
                native_codex::command(&path, &home, &cwd, network == Network::Enabled)
                    .map(|cmd| (cmd, Some(guard)))
            } else {
                sandbox::command(&path, launch, &cwd, &home).map(|cmd| (cmd, None))
            }
        })
        .await?
        .map_err(|error| {
            if error.to_string() == "reauth_required" {
                error
            } else {
                error.context("sandbox_unavailable")
            }
        })
    }
}

fn spawn(mut cmd: Command) -> Result<Child> {
    #[cfg(target_os = "macos")]
    cmd.process_group(0);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("sandbox_unavailable")
}
