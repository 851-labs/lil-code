//! Resolve private worker paths and run a provider under its sandbox.
//! A connection owns the login view, child and process group as one unit.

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
    if matches!(
        task.provider,
        Provider::ClaudeLogin | Provider::ClaudeProject
    ) {
        return claude::run(providers, task, output, &home).await;
    }
    let adapter = Adapter::for_provider(&task.provider)?;
    let mut connection = open(adapter, providers, home, &task).await?;
    let mut io = Peer::connect(&mut connection.child, output, &task)?;
    match adapter {
        Adapter::Codex => codex::run(&mut io, &task).await?,
        _ => opencode::run(&mut io, &task).await?,
    }
    io.finish()
}

struct Connection {
    child: Child,
    #[cfg(target_os = "macos")]
    _group: crate::Group,
    _login: Option<native_codex::LoginView>,
}

async fn open(
    adapter: Adapter,
    providers: &Providers,
    home: PathBuf,
    task: &Task,
) -> Result<Connection> {
    let (mut cmd, _login) = adapter.command(providers, home.clone(), task).await?;
    match &task.provider {
        Provider::OpenCode(key) => opencode::configure(&mut cmd, task.access, key),
        Provider::Gemini(key) | Provider::Antigravity(key) => {
            configure_google(&mut cmd, &home, task, key)?
        }
        Provider::CodexKey(_) => native_codex::restrict(&mut cmd),
        _ => {}
    }
    let child = spawn(cmd)?;
    #[cfg(target_os = "macos")]
    let _group = super::Group::watch(child.id().context("Missing worker process")?)
        .context("sandbox_unavailable")?;
    Ok(Connection {
        child,
        _login,
        #[cfg(target_os = "macos")]
        _group,
    })
}

// Both ACP clients use an explicit key in a private, empty environment.
// Never enable project tools, shell access or login discovery for these clients.
fn configure_google(cmd: &mut Command, home: &Path, task: &Task, key: &str) -> Result<()> {
    use std::io::Write;
    ensure!(task.access == Access::None, "sandbox_unavailable");
    let model = task
        .model
        .as_deref()
        .filter(|m| crate::gemini_model(m))
        .context("model_unavailable")?;
    cmd.env("GEMINI_API_KEY", key);
    if matches!(task.provider, Provider::Gemini(_)) {
        let settings = home.join(".gemini");
        native_codex::directory(&settings)?;
        let mut file = tempfile::NamedTempFile::new_in(&settings)?;
        let config = serde_json::json!({
            "security":{"auth":{"selectedType":"gemini-api-key"}},
            "tools":{"core":[]},
            "general":{"enableAutoUpdate":false,"enableAutoUpdateNotification":false},
            "telemetry":{"enabled":false}, "privacy":{"usageStatisticsEnabled":false},
            "model":{"name":model}
        });
        file.write_all(&serde_json::to_vec(&config)?)?;
        file.persist(settings.join("settings.json"))?;
        cmd.env("GEMINI_CLI_HOME", home)
            .env("GEMINI_CLI_NO_RELAUNCH", "true")
            .env("GEMINI_CLI_DISABLE_AUTO_UPDATE", "true")
            .env("GEMINI_TELEMETRY_ENABLED", "false");
    }
    Ok(())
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
    // The process has no direct checkout. Its private home expires with
    // the worker and is never handed to a different authority.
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

#[derive(Clone, Copy)]
enum Adapter {
    Codex,
    OpenCode,
    Gemini,
    Antigravity,
}

impl Adapter {
    fn for_provider(p: &Provider) -> Result<Self> {
        Ok(match p {
            Provider::CodexKey(_) | Provider::CodexLogin | Provider::CodexProject => Self::Codex,
            Provider::OpenCode(_) => Self::OpenCode,
            Provider::Gemini(_) => Self::Gemini,
            Provider::Antigravity(_) => Self::Antigravity,
            _ => bail!("Not a JSON-RPC provider"),
        })
    }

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
            Self::Gemini => (
                providers.gemini.as_deref().context("No Gemini CLI")?,
                Launch::Gemini { network },
            ),
            Self::Antigravity => (
                providers
                    .antigravity
                    .as_deref()
                    .context("No Antigravity CLI")?,
                Launch::Antigravity { network },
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
