//! Scrubbed command construction and bounded, deadline-aware execution.
use super::unavailable;
use crate::error::Result;
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    io::{self, Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const MAX_LIST: usize = 512 * 1024;

// Deliberately do not inherit a caller's Git directory, index, credential
// helpers, environment rewrites, askpass program, user config or pager.
pub(crate) fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("/usr/bin/git");
    cmd.current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .args(["--no-pager", "--no-replace-objects"]);
    for setting in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "core.attributesFile=/dev/null",
        "core.excludesFile=/dev/null",
        "credential.helper=",
        "gc.auto=0",
        "maintenance.auto=false",
        "submodule.recurse=false",
        "core.quotePath=true",
        "core.bigFileThreshold=8m",
        "hook.post-checkout.enabled=false",
        "hook.post-index-change.enabled=false",
        "hook.reference-transaction.enabled=false",
    ] {
        cmd.args(["-c", setting]);
    }
    cmd
}

pub(crate) fn diff(root: &Path, untracked: bool) -> Command {
    let mut cmd = git(root);
    cmd.arg("diff");
    if untracked {
        cmd.arg("--no-index");
    }
    cmd.args([
        "--no-renames",
        "--no-color",
        "--no-textconv",
        "--no-ext-diff",
        "--ignore-submodules=all",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    cmd
}

pub(crate) struct Output {
    pub(crate) status: ExitStatus,
    pub(crate) bytes: Vec<u8>,
    pub(crate) truncated: bool,
}

// Pipe instead of Command::output so even a giant patch cannot exhaust the
// server. Stop the whole command group if a checkout or filesystem stalls.
pub(crate) fn run(cmd: &mut Command, limit: usize, deadline: Instant) -> Result<Output> {
    run_with_input(cmd, limit, deadline, None)
}

pub(crate) fn run_with_input(
    cmd: &mut Command,
    limit: usize,
    deadline: Instant,
    input: Option<&[u8]>,
) -> Result<Output> {
    if Instant::now() >= deadline {
        return Err(unavailable());
    }
    let mut child = cmd
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|_| unavailable())?;

    let bytes = read_pipes(&mut child, input, limit, deadline).inspect_err(|_| {
        let _ = stop(&mut child);
    })?;
    let truncated = bytes.len() > limit;
    let status = if truncated {
        stop(&mut child)?
    } else {
        wait_until(&mut child, deadline)?
    };
    Ok(Output {
        status,
        bytes,
        truncated,
    })
}

// A pipe can block on either stdin or stdout. Keep both off the thread
// responsible for enforcing the deadline. Retain one byte past the output
// budget to distinguish a complete response from a truncated prefix.
fn read_pipes(
    child: &mut Child,
    input: Option<&[u8]>,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<u8>> {
    let stdout = child.stdout.take().ok_or_else(unavailable)?;
    let stdin = match input {
        Some(data) => Some((
            child.stdin.take().ok_or_else(unavailable)?,
            Zeroizing::new(data.to_vec()),
        )),
        None => None,
    };

    let (tx, rx) = mpsc::sync_channel(1);
    let _reader = thread::Builder::new()
        .spawn(move || {
            let transfer = || -> io::Result<Vec<u8>> {
                if let Some((mut stdin, data)) = stdin {
                    stdin.write_all(&data)?;
                }
                let mut bytes = Vec::new();
                stdout
                    .take((limit as u64).saturating_add(1))
                    .read_to_end(&mut bytes)?;
                Ok(bytes)
            };
            let _ = tx.send(transfer());
        })
        .map_err(|_| unavailable())?;

    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())
}

// Closing stdout does not imply process exit. Apply the same deadline to
// both phases so an early pipe close cannot leave a stalled process behind.
fn wait_until(child: &mut Child, deadline: Instant) -> Result<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait().map_err(|_| unavailable())? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = stop(child);
            return Err(unavailable());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn stop(child: &mut Child) -> Result<ExitStatus> {
    // process_group(0) made this child the leader. Reap only after signaling
    // the group so the PID cannot have been recycled for another process.
    if kill_process_group(Pid::from_child(child), Signal::KILL).is_err() {
        let _ = child.kill();
    }
    child.wait().map_err(|_| unavailable())
}

pub(crate) fn checked(cmd: &mut Command, deadline: Instant) -> Result<Vec<u8>> {
    let out = run(cmd, MAX_LIST, deadline)?;
    if out.truncated || !out.status.success() {
        return Err(unavailable());
    }
    Ok(out.bytes)
}
