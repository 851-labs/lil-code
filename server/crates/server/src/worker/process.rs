//! Resolve private worker paths and run a provider under its sandbox.
//! Keep the login view, child and process group in scope until the adapter
//! returns or the supervisor drops this future.

use super::{
    Interrupted, Job, Peer, Providers, Task, Transcript, claude, codex, native_codex, opencode,
};
use crate::sandbox::{self, Checkout, Launch, Network};
use anyhow::{Context, Result, ensure};
use lil_code_protocol::Access;
use std::{
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::process::{Child, Command};

pub(super) async fn run(job: Job, output: Transcript) -> Result<()> {
    let app = &output.sink.app;
    let profile = app.lock().map_err(|_| Interrupted)?.profile.clone();
    let (home, cwd) = directories(&profile, &job)?;
    let task = Task {
        prompt: job.prompt,
        cwd,
        image_urls: job.image_urls,
        native_login: job.native_login,
        edit: job.thread.access == Access::Edit,
        session: job.session,
        model: job.thread.model,
        effort: job.thread.effort,
        credential: job.credential,
    };
    if job.thread.agent == "claude" {
        return claude::run(task, output, &home).await;
    }

    let adapter = if job.thread.agent == "codex" {
        Adapter::Codex
    } else {
        Adapter::OpenCode
    };
    let (mut cmd, _login) = adapter.command(&app.providers, home, &task).await?;
    if matches!(adapter, Adapter::OpenCode) {
        opencode::configure(&mut cmd, &task);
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
    io.finish(&task)
}

fn directories(profile: &Path, job: &Job) -> Result<(PathBuf, PathBuf)> {
    let thread_id = &job.thread.thread_id;
    if !job.native_login {
        let home = profile.join("workers").join(thread_id);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&home)?;
        return Ok((home, job.folder.clone()));
    }

    // Native workers receive a separate private home and an empty cwd.
    ensure!(
        uuid::Uuid::parse_str(thread_id)?.to_string() == *thread_id,
        "Invalid thread ID"
    );
    let root = profile.join("native-workers");
    let private = root.join(thread_id);
    let home = private.join("home");
    let empty = private.join("empty");
    for dir in [&root, &private, &home, &empty] {
        native_codex::directory(dir).context("sandbox_unavailable")?;
    }
    Ok((home, empty))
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
        let checkout = if task.edit {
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
        let native_login = task.native_login;
        // Only a read-only Codex session may enter the separate native launcher.
        if native_login {
            ensure!(
                matches!(self, Self::Codex) && !task.edit && task.credential.is_empty(),
                "sandbox_unavailable"
            );
        }
        tokio::task::spawn_blocking(move || {
            if native_login {
                let guard = native_codex::LoginView::for_home(&home);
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
