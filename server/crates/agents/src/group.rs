//! Bubblewrap has --die-with-parent on Linux. On macOS a separate process
//! in the worker's group owns a read-only lease. Only the server holds the
//! writer. Even SIGKILL closes the pipe and the watcher kills the group.
//! Its own membership keeps the group ID from being reused.

use anyhow::{Context, Result};
use rustix::process::{self, Pid, Signal};
use std::process::Stdio;
use tokio::process::{Child, Command};

/// Process group lease for a child launched with a new group on macOS.
pub struct Group {
    pid: Pid,
    watcher: Option<Child>,
}

impl Group {
    /// Kill the group on drop or if the supervising process exits abruptly.
    pub fn watch(id: u32) -> Result<Self> {
        let raw = i32::try_from(id)?;
        let pid = Pid::from_raw(raw)
            .filter(|pid| *pid != Pid::INIT)
            .context("Invalid provider process group")?;
        // Arm cleanup before spawn so a failed watcher also kills the group.
        let mut guard = Self { pid, watcher: None };
        // The fixed shell program only receives the new process group number.
        let watcher = Command::new("/bin/sh")
            .args([
                "-c",
                r#"IFS= read -r stop || kill -KILL -- "-$1""#,
                "lil-code-lease",
            ])
            .arg(id.to_string())
            .env_clear()
            .current_dir("/")
            .process_group(raw)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        guard.watcher = Some(watcher);
        Ok(guard)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let _ = process::kill_process_group(self.pid, Signal::KILL);
    }
}
