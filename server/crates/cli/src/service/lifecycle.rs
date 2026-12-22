//! The service manager owns process state. The private runtime files identify
//! the matching server and provide authenticated health and idle-stop checks.
use super::{
    Config, Service,
    files::{Paths, UNIT_TEXT, check_dir, publish, regular},
};
use anyhow::{Context, Result, ensure};
use lil_code_client::Client;
use serde_json::{Value, json};
use std::{
    fs::{self, DirBuilder},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{sleep, timeout};
use zeroize::Zeroizing;

impl Config {
    fn check_paths(&mut self) -> Result<()> {
        ensure!(self.profile.is_absolute(), "Use an absolute profile path");
        crate::serve::resolve_executables([&mut self.gemini, &mut self.antigravity])?;
        for path in [&self.codex, &self.claude, &self.opencode, &self.gh]
            .into_iter()
            .flatten()
        {
            ensure!(
                path.is_absolute() && path.is_file(),
                "Use absolute provider executable paths"
            );
        }
        Ok(())
    }

    fn prepare_profile(&mut self, paths: &Paths) -> Result<()> {
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&self.profile)?;
        check_dir(&self.profile, true)?;
        // systemd removes runtime files on stop. Resolve symlinked parents
        // before checking that the profile is separate from managed data.
        self.profile = self.profile.canonicalize()?;
        let runtime = paths.runtime_root.canonicalize()?;
        let managed = paths.root.canonicalize()?;
        ensure!(
            !self.profile.starts_with(runtime)
                && !self.profile.starts_with(&managed)
                && !managed.starts_with(&self.profile),
            "Keep the profile outside the runtime and installation directories"
        );
        Ok(())
    }
}

impl Service {
    pub(super) async fn status(&self) -> Result<Value> {
        let state = self.state().await?;
        let ready = if state.state == "active" {
            self.paths.healthy(Some(state.pid)).await.ok()
        } else {
            None
        };
        Ok(json!({
            "installed": state.installed,
            "enabled": state.enabled,
            "state": state.state,
            "pid": state.pid,
            "healthy": ready.is_some(),
            "version": ready.as_ref().map(|r| &r.version),
            "apiVersion": ready.is_some().then_some(1),
        }))
    }

    pub(super) async fn client(&self) -> Result<Client> {
        let state = self.state().await?;
        ensure!(
            state.state == "active",
            "Start the service before connecting"
        );
        self.paths.ready(Some(state.pid))?.client()
    }

    pub(super) async fn start(&self) -> Result<()> {
        // systemd counts clean manual starts against the same limit as
        // crash retries. Reset only this stopped unit on an explicit start.
        // Automatic retries enter `service run` and retain the limit.
        if self.state().await?.stopped() {
            // systemd may already have unloaded an inactive unit.
            let _ = self.manage("reset-failed").await;
        }
        self.manage("start").await?;
        let state = self.state().await?;
        ensure!(state.state == "active", "Service failed to start");
        self.paths
            .healthy(Some(state.pid))
            .await
            .context("Authenticated service health check failed")?;
        Ok(())
    }

    pub(super) async fn stop(&self) -> Result<()> {
        let state = self.state().await?;
        if state.stopped() {
            return Ok(());
        }
        ensure!(
            state.state == "active" && state.pid > 0,
            "Service is changing state. Retry after it settles"
        );
        self.paths.request_stop(state.pid).await?;
        timeout(Duration::from_secs(55), async {
            while !self.state().await?.stopped() {
                sleep(Duration::from_millis(150)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("Timed out waiting for a graceful stop")?
    }

    pub(super) async fn restart(&self) -> Result<()> {
        self.stop().await?;
        self.start().await
    }

    pub(super) async fn install(
        &self,
        mut config: Config,
        password: Zeroizing<String>,
        executable: &Path,
    ) -> Result<()> {
        config.check_paths()?;
        let _lock = self.paths.prepare(true)?;
        ensure!(
            !self.state().await?.installed,
            "A lil-code.service unit already exists"
        );
        config.prepare_profile(&self.paths)?;
        let encrypted = self.encrypt(&password).await?;
        drop(password);

        let mut installed = Vec::new();
        let result = self
            .publish_and_start(&config, executable, &encrypted, &mut installed)
            .await;
        if result.is_err() {
            self.undo_install(installed).await?;
        }
        result
    }

    // Record each successful no-clobber publish. Cleanup must leave any
    // pre-existing files and the persistent profile alone.
    async fn publish_and_start(
        &self,
        config: &Config,
        executable: &Path,
        encrypted: &[u8],
        installed: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let paths = &self.paths;
        let binary = paths.binary();
        publish(&binary, regular(executable)?, 0o700)?;
        installed.push(binary);
        let credential = paths.root.join("profile.cred");
        publish(&credential, encrypted, 0o600)?;
        installed.push(credential);
        let config_path = paths.root.join("service.json");
        publish(&config_path, serde_json::to_vec(config)?.as_slice(), 0o600)?;
        installed.push(config_path);
        publish(&paths.unit, UNIT_TEXT.as_bytes(), 0o600)?;
        installed.push(paths.unit.clone());

        self.manage("daemon-reload").await?;
        self.manage("enable").await?;
        self.start().await
    }

    async fn undo_install(&self, installed: Vec<PathBuf>) -> Result<()> {
        if installed.contains(&self.paths.unit) {
            self.manage("stop")
                .await
                .context("Check the partially installed user service")?;
            self.manage("disable").await?;
        }
        for path in installed.into_iter().rev() {
            fs::remove_file(path)?;
        }
        self.manage("daemon-reload").await
    }

    pub(super) async fn uninstall(&self) -> Result<()> {
        self.stop().await?;
        self.manage("disable").await?;
        self.forget_prior()?;
        let paths = &self.paths;
        for path in [
            paths.binary(),
            paths.root.join("profile.cred"),
            paths.root.join("service.json"),
            paths.unit.clone(),
        ] {
            fs::remove_file(path)?;
        }
        self.manage("daemon-reload").await
    }
}
