//! An approved test runs in a disposable copy of visible sources. No
//! provider home, host environment, Git directory or real checkout is mounted.
use super::{Sink, declined, failure};
use anyhow::{Context, Result, ensure};
use lil_code_agents::{Interrupted, ProjectResult};
use lil_code_projects::{Checkout, CommandSources};
use lil_code_protocol::ToolOutcome;
use lil_code_sandbox::{Launch, command};
use serde_json::json;
use std::{
    fs::DirBuilder,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    task::spawn_blocking,
    time::timeout,
};

const MAX_OUTPUT: u64 = 32 * 1024;
const DEADLINE: Duration = Duration::from_secs(120);

// Refuse control characters and invisible direction changes that would
// make the displayed command differ from the bytes passed to the shell.
fn unsafe_for_preview(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' |
            '\u{2066}'..='\u{2069}' | '\u{feff}'
        )
}

impl Sink {
    pub(super) async fn run_command(
        &self,
        root: Checkout,
        script: String,
    ) -> Result<ProjectResult> {
        if script.is_empty()
            || script.len() > 4096
            || script.trim() != script
            || script.starts_with('-')
            || script.chars().any(unsafe_for_preview)
        {
            return Ok(failure(
                "Use a single-line shell command of 1 to 4096 bytes.",
            ));
        }
        let profile = self
            .app
            .lock()
            .map_err(|_| Interrupted)?
            .profile()
            .to_owned();
        let Ok(copy) = spawn_blocking(move || Scratch::prepare(&root, &profile)).await? else {
            return Ok(failure(
                "Could not prepare the bounded, isolated project copy.",
            ));
        };
        // Approval clients intentionally reject unrecognized fields. Keep
        // diagnostic details on the result, outside the reviewed action.
        let action = json!({
            "kind":"command","cwd":self.folder,"command":script,
            "isolatedCopy":true,"network":false
        });
        if !self.clone().approve(action).await? {
            return Ok(declined());
        }
        self.checkout()?;
        match timeout(DEADLINE, copy.run(self, &script)).await {
            Err(_) => Ok(failure("The isolated command timed out.")),
            Ok(Err(error)) if error.is::<Interrupted>() => Err(error),
            Ok(Err(_)) => Ok(failure(
                "The isolated command failed to launch or exceeded the output limit.",
            )),
            Ok(Ok(reply)) => Ok(reply),
        }
    }
}

struct Scratch {
    root: TempDir,
    cwd: PathBuf,
    home: PathBuf,
    sources: CommandSources,
}

impl Scratch {
    fn prepare(checkout: &Checkout, profile: &Path) -> Result<Self> {
        let root = tempfile::Builder::new()
            .prefix("command-")
            .tempdir_in(profile)?;
        let cwd = root.path().join("project");
        let home = root.path().join("home");
        DirBuilder::new().mode(0o700).create(&home)?;
        let sources = checkout.copy_command_sources(&cwd)?;
        Ok(Self {
            root,
            cwd,
            home,
            sources,
        })
    }

    async fn run(&self, sink: &Sink, script: &str) -> Result<ProjectResult> {
        let mut cmd = command(
            Path::new("/bin/sh"),
            Launch::ProjectCommand,
            &self.cwd,
            &self.home,
        )?;
        cmd.args(["-c", script])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "macos")]
        cmd.process_group(0);
        let mut child = {
            let db = sink.app.lock().map_err(|_| Interrupted)?;
            sink.authorized(&db).map_err(|_| Interrupted)?;
            cmd.spawn()?
        };
        #[cfg(target_os = "macos")]
        let _group = lil_code_agents::Group::watch(child.id().context("Missing command process")?)?;
        let stdout = child.stdout.take().context("Missing stdout")?;
        let stderr = child.stderr.take().context("Missing stderr")?;
        let (out, err, status) =
            tokio::try_join!(self.output(stdout), self.output(stderr), async {
                Ok::<_, anyhow::Error>(child.wait().await?)
            })?;
        let text = json!({
            "exitCode":status.code(), "stdout":out, "stderr":err,
            "isolatedCopy":true, "omittedEntries":self.sources.omitted_entries,
            "sources":self.sources,"writesPersist":false,"network":false,
            "timeoutMs":DEADLINE.as_millis()
        })
        .to_string();
        Ok(ProjectResult {
            outcome: if status.success() {
                ToolOutcome::Completed
            } else {
                ToolOutcome::Failed
            },
            summary: format!("Test command\n{script}\n{text}"),
            text,
        })
    }

    async fn output(&self, stream: impl AsyncRead + Unpin) -> Result<String> {
        let mut bytes = Vec::new();
        stream.take(MAX_OUTPUT + 1).read_to_end(&mut bytes).await?;
        ensure!(bytes.len() as u64 <= MAX_OUTPUT, "Command output limit");
        Ok(String::from_utf8_lossy(&bytes)
            .replace(self.root.path().to_string_lossy().as_ref(), "[scratch]"))
    }
}
