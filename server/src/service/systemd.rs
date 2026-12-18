use super::files::{Paths, UNIT, read_private};
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};
use zeroize::Zeroizing;

pub(super) struct Tools {
    pub(super) manager: PathBuf,
    pub(super) credentials: PathBuf,
    pub(super) journal: PathBuf,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            manager: "/usr/bin/systemctl".into(),
            credentials: "/usr/bin/systemd-creds".into(),
            journal: "/usr/bin/journalctl".into(),
        }
    }
}

pub(super) struct Service {
    pub(super) paths: Paths,
    pub(super) tools: Tools,
}

pub(super) struct State {
    pub(super) state: String,
    pub(super) pid: u32,
    pub(super) installed: bool,
    pub(super) enabled: bool,
}

impl State {
    pub(super) fn stopped(&self) -> bool {
        self.pid == 0 && matches!(self.state.as_str(), "inactive" | "failed")
    }
}

const MANAGER_ERROR: &str = "Check systemctl --user and your Linux login session";

impl Service {
    fn command(&self, exe: &Path) -> Command {
        let mut command = Command::new(exe);
        command
            .env_clear()
            .env("LANG", "C")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.paths.home)
            .env("XDG_RUNTIME_DIR", &self.paths.runtime_root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }

    pub(super) async fn encrypt(&self, secret: &str) -> Result<Zeroizing<Vec<u8>>> {
        self.credential("encrypt", secret.as_bytes()).await
    }

    pub(super) async fn decrypt(&self) -> Result<Zeroizing<String>> {
        let cipher = read_private(&self.paths.root.join("profile.cred"), 65536)?;
        let plain = self.credential("decrypt", &cipher).await?;
        let secret = std::str::from_utf8(&plain)?;
        ensure!(
            (12..=4096).contains(&secret.len()) && !secret.contains(['\r', '\n', '\0']),
            "Invalid service credential"
        );
        Ok(Zeroizing::new(secret.to_owned()))
    }

    // On Debian 13 the user manager cannot read the host key directly.
    // systemd-creds brokers user-scoped operations over systemd's IPC.
    async fn credential(&self, operation: &str, input: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        const ERROR: &str =
            "User credential operation failed. Check systemd 256+ and systemd-creds --user support";
        let mut child = self
            .command(&self.tools.credentials)
            .args(["--user", "--name=lil-code.passphrase", operation, "-", "-"])
            .stdin(Stdio::piped())
            .spawn()
            .context(ERROR)?;
        let mut stdin = child.stdin.take().context(ERROR)?;
        let out = timeout(Duration::from_secs(30), async {
            stdin.write_all(input).await?;
            drop(stdin);
            child.wait_with_output().await
        })
        .await
        .context(ERROR)?
        .context(ERROR)?;
        let data = Zeroizing::new(out.stdout);
        ensure!(
            out.status.success() && !data.is_empty() && data.len() < 65536,
            ERROR
        );
        Ok(data)
    }

    pub(super) async fn state(&self) -> Result<State> {
        let mut cmd = self.command(&self.tools.manager);
        cmd.args([
            "--user",
            "--no-pager",
            "show",
            "--property=ActiveState,MainPID,LoadState,UnitFileState",
            UNIT,
        ]);
        let out = timeout(Duration::from_secs(5), cmd.output())
            .await
            .context(MANAGER_ERROR)?
            .context(MANAGER_ERROR)?;
        let text = std::str::from_utf8(&out.stdout)?;
        let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key));
        let installed = field("LoadState=").context(MANAGER_ERROR)? != "not-found";
        ensure!(out.status.success() || !installed, MANAGER_ERROR);
        let state = field("ActiveState=").context(MANAGER_ERROR)?;
        ensure!(
            matches!(
                state,
                "inactive"
                    | "active"
                    | "activating"
                    | "deactivating"
                    | "failed"
                    | "reloading"
                    | "refreshing"
                    | "maintenance"
            ),
            MANAGER_ERROR
        );
        Ok(State {
            state: state.into(),
            pid: field("MainPID=").unwrap_or("0").parse()?,
            installed,
            enabled: field("UnitFileState=") == Some("enabled"),
        })
    }

    pub(super) async fn manage(&self, action: &str) -> Result<()> {
        let mut cmd = self.command(&self.tools.manager);
        cmd.args(["--user", "--no-pager", action]);
        if action != "daemon-reload" {
            cmd.arg(UNIT);
        }
        let status = timeout(Duration::from_secs(65), cmd.stdout(Stdio::null()).status())
            .await
            .context("Timed out waiting for the user service manager")?
            .context(MANAGER_ERROR)?;
        ensure!(
            status.success(),
            "systemctl --user {action} failed. Run lil-code service logs and diagnostics"
        );
        Ok(())
    }

    pub(super) async fn logs(&self, lines: u16) -> Result<Vec<String>> {
        let mut cmd = self.command(&self.tools.journal);
        cmd.args([
            "--user",
            "--no-pager",
            "--unit",
            UNIT,
            "-o",
            "cat",
            "-n",
            &lines.to_string(),
        ]);
        let out = timeout(Duration::from_secs(5), cmd.output()).await??;
        ensure!(out.status.success(), "Cannot read this user's journal");
        // Never return arbitrary journal text, even when a provider crashes.
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|line| super::runner::MESSAGES.contains(line))
            .map(str::to_string)
            .collect())
    }
}
