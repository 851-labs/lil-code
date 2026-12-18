//! One client-owned host session. The worker owns its shell, while the
//! session can outlive the worker to serve final output and exit status.
use crate::{
    Error, Input, Result, Size,
    history::History,
    pty::{Shell, Window},
};
use lil_code_protocol::{Terminal, TerminalOutput};
use std::{
    collections::VecDeque,
    io,
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use zeroize::Zeroizing;

const QUEUE_LIMIT: usize = 16;
type Bytes = Zeroizing<Vec<u8>>;

// A single lock makes an input enqueue atomic with the exit check and
// queue purge. The worker releases it before touching the PTY or waiting.
struct State {
    history: History,
    input: VecDeque<Bytes>,
    reserved: usize,
}

struct Shared {
    state: Mutex<State>,
    stop: AtomicBool,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Immutable launch details for the caller's access and checkout checks.
pub struct Origin {
    /// Local client that opened the shell.
    pub client_id: String,
    /// Trusted local project chosen by that client.
    pub project_id: String,
    /// Optional thread whose checkout was selected.
    pub thread_id: Option<String>,
    /// Initial working directory, which the shell is free to leave.
    pub directory: PathBuf,
    /// Expected Unix device and inode of that directory.
    pub identity: (u64, u64),
}

/// A shell and its retained output. Look up a fresh handle after authorization
/// for each request. Removing a session stops it even when a handle is held.
pub struct Session {
    origin: Origin,
    shared: Arc<Shared>,
    window: Window,
    task: Option<JoinHandle<()>>,
}

impl Session {
    pub(super) fn start(id: String, origin: Origin, size: Size) -> Result<(Terminal, Self)> {
        let (columns, rows) = size.cells();
        let info = Terminal {
            terminal_id: id,
            project_id: origin.project_id.clone(),
            thread_id: origin.thread_id.clone(),
            columns,
            rows,
            running: true,
            exit_code: None,
            exit_signal: None,
            first_cursor: 0,
            cursor: 0,
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                history: History::new(info.clone()),
                input: VecDeque::new(),
                reserved: 0,
            }),
            stop: AtomicBool::new(false),
        });
        let (shell, window) = Shell::spawn(&origin.directory, origin.identity, size)
            .map_err(|_| Error::Unavailable)?;
        let io = shared.clone();
        let task = thread::Builder::new()
            .name("lil-code-pty".into())
            .spawn(move || io.serve(shell))
            .map_err(|_| Error::Unavailable)?;
        Ok((
            info,
            Self {
                origin,
                shared,
                window,
                task: Some(task),
            },
        ))
    }

    /// The original client and checkout, independent of the shell's current path.
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// Snapshot process status, size and byte offsets without reading output.
    pub fn info(&self) -> Terminal {
        self.shared.state().history.info.clone()
    }

    /// Whether the shell can still accept writes.
    pub fn running(&self) -> bool {
        !self.shared.stop.load(Ordering::Acquire) && self.shared.state().history.info.running
    }

    /// Read up to 64 KiB from an absolute byte cursor, including after exit.
    /// Continue with the returned next cursor. A truncated frame starts at
    /// the oldest retained byte in the 256 KiB ring.
    pub fn read(&self, cursor: u64, limit: Option<u32>) -> Result<TerminalOutput> {
        self.shared.state().history.read(cursor, limit)
    }

    /// Reserve space in the bounded queue without writing to the PTY.
    pub fn prepare_input(self: &Arc<Self>, input: Input) -> Result<PendingInput> {
        let mut state = self.shared.state();
        if !state.history.info.running || self.shared.stop.load(Ordering::Acquire) {
            return Err(Error::Exited);
        }
        if state.input.len() + state.reserved >= QUEUE_LIMIT {
            return Err(Error::Busy);
        }
        state.reserved += 1;
        Ok(PendingInput {
            session: Arc::downgrade(self),
            input: Some(input),
        })
    }

    /// Set the PTY window and its reported dimensions together.
    pub fn resize(&self, size: Size) -> Result<()> {
        let mut state = self.shared.state();
        if !state.history.info.running || self.shared.stop.load(Ordering::Acquire) {
            return Err(Error::Exited);
        }
        self.window.resize(size)?;
        (state.history.info.columns, state.history.info.rows) = size.cells();
        Ok(())
    }

    fn wake(&self) {
        if let Some(task) = &self.task {
            task.thread().unpark()
        }
    }

    pub(super) fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
        self.wake();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        if let Some(task) = self.task.take() {
            // Bound cleanup for a child in uninterruptible kernel I/O.
            // The worker still reaps it when the OS releases the process.
            for _ in 0..100 {
                if task.is_finished() {
                    let _ = task.join();
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

/// A reserved input frame. Dropping it cancels delivery and wipes the bytes.
/// This handle cannot keep the shell alive or target a replacement session.
#[must_use = "deliver the frame or drop it to cancel"]
pub struct PendingInput {
    session: Weak<Session>,
    input: Option<Input>,
}

impl PendingInput {
    /// Release the frame to the worker if the original shell still runs.
    pub fn deliver(mut self) {
        if let Some(session) = self.session.upgrade() {
            let mut state = session.shared.state();
            if let Some(input) = self.input.take() {
                state.reserved -= 1;
                if state.history.info.running && !session.shared.stop.load(Ordering::Acquire) {
                    state.input.push_back(input.0);
                    session.wake();
                }
            }
        }
    }
}

impl Drop for PendingInput {
    fn drop(&mut self) {
        if self.input.is_some()
            && let Some(session) = self.session.upgrade()
        {
            session.shared.state().reserved -= 1;
        }
    }
}

impl Shared {
    fn serve(&self, shell: Shell) {
        let mut pending: Option<(Bytes, usize)> = None;
        let mut buf = Zeroizing::new([0; 8192]);
        let mut backoff_ms = 1;
        while !self.stop.load(Ordering::Acquire) {
            let mut progress = self.drain(&shell, &mut buf);
            if !shell.running() {
                break;
            }
            if pending.is_none() {
                pending = self.state().input.pop_front().map(|data| (data, 0));
            }
            if let Some((data, offset)) = &mut pending {
                match shell.write(&data[*offset..]) {
                    Ok(0) => break,
                    Ok(n) => {
                        *offset += n;
                        if *offset == data.len() {
                            pending = None;
                        }
                        progress = true;
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) => {}
                    Err(_) => break,
                }
            }
            if progress {
                backoff_ms = 1;
            } else {
                // Input and stop unpark immediately. Back off for idle shells
                // while keeping bursty PTY output responsive on both hosts.
                thread::park_timeout(Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(32);
            }
        }
        self.drain(&shell, &mut buf);
        let status = shell.finish();
        let mut state = self.state();
        state.history.info.running = false;
        state.history.info.exit_code = status.and_then(|s| s.code());
        state.history.info.exit_signal = status.and_then(|s| s.signal());
        state.input.clear();
    }

    // Bound each pass so an endless producer cannot starve stop or input.
    fn drain(&self, shell: &Shell, buf: &mut [u8; 8192]) -> bool {
        let mut progress = false;
        for _ in 0..16 {
            match shell.read(buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    self.state().history.append(&buf[..n]);
                    progress = true;
                }
            }
        }
        progress
    }
}
