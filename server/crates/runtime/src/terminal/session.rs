//! One client-owned host session. The worker owns its shell, while the
//! session can outlive the worker to serve final output and exit status.
use super::{
    history::History,
    pty::{Shell, Window, Winsize},
};
use crate::{Error, Result};
use lil_code_protocol::{Grant, ReadTerminal, Terminal, TerminalOutput};
use std::{
    collections::VecDeque,
    io,
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use zeroize::Zeroizing;

const QUEUE_LIMIT: usize = 16;
type Input = Zeroizing<Vec<u8>>;

// A single lock makes an input enqueue atomic with the exit check and
// queue purge. The worker releases it before touching the PTY or waiting.
struct State {
    history: History,
    input: VecDeque<Input>,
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

pub(crate) struct Session {
    pub(super) client: String,
    pub(super) project: String,
    pub(super) thread: Option<String>,
    pub(super) cwd: PathBuf,
    pub(super) identity: (u64, u64),
    shared: Arc<Shared>,
    window: Window,
    task: Option<JoinHandle<()>>,
}

impl Session {
    pub(super) fn start(
        cwd: &Path,
        expected: (u64, u64),
        dimensions: Winsize,
        info: Terminal,
        client: &str,
    ) -> io::Result<Self> {
        let project = info.project_id.clone();
        let thread = info.thread_id.clone();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                history: History::new(info),
                input: VecDeque::new(),
            }),
            stop: AtomicBool::new(false),
        });
        let (shell, window) = Shell::spawn(cwd, expected, dimensions)?;
        let io = shared.clone();
        let task = thread::Builder::new()
            .name("lil-code-pty".into())
            .spawn(move || io.serve(shell))?;
        Ok(Self {
            client: client.into(),
            project,
            thread,
            cwd: cwd.to_owned(),
            identity: expected,
            shared,
            window,
            task: Some(task),
        })
    }

    pub(super) fn visible(&self, grant: &Grant) -> bool {
        grant.permits(&self.project) && (grant.allows("admin") || self.client == grant.client_id)
    }

    pub(super) fn info(&self) -> Terminal {
        self.shared.state().history.info.clone()
    }

    pub(super) fn running(&self) -> bool {
        self.shared.state().history.info.running
    }

    pub(super) fn read(&self, query: &ReadTerminal) -> Result<TerminalOutput> {
        self.shared.state().history.read(query)
    }

    pub(super) fn check_input_capacity(&self) -> Result<()> {
        if self.shared.state().input.len() >= QUEUE_LIMIT {
            return Err(Error::conflict(
                "terminal_busy",
                "Retry when terminal input drains",
            ));
        }
        Ok(())
    }

    pub(super) fn enqueue(&self, data: Input) {
        // An exit can race the Ack commit. Never retain input after exit.
        let mut state = self.shared.state();
        if state.history.info.running {
            state.input.push_back(data);
            self.wake();
        }
    }

    pub(super) fn resize(&self, dimensions: Winsize) -> Result<()> {
        self.window.resize(dimensions)?;
        let mut state = self.shared.state();
        state.history.info.columns = dimensions.ws_col;
        state.history.info.rows = dimensions.ws_row;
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
            // Never leave the API database mutex waiting indefinitely for
            // a child in uninterruptible kernel I/O. Its IO thread still owns
            // the child and reaps it when the OS releases the process.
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

impl Shared {
    fn serve(&self, shell: Shell) {
        let mut pending: Option<(Input, usize)> = None;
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
