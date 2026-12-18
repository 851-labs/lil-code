//! Native terminals are host-user shells, not the provider sandbox. Only
//! process handles and a bounded byte history live here. Never put output,
//! typed data or shell environment in a receipt, replicated record or event.
use crate::{App, Error, Result, api::Call, checkout, threads, uid};
use base64::{Engine, engine::general_purpose::STANDARD};
use lil_code_protocol::{
    Ack, CloseTerminal, Grant, ListTerminals, OpenTerminal, ReadTerminal, ResizeTerminal, Terminal,
    TerminalInput, TerminalOutput, Terminals,
};
use rustix::{
    fs::{Mode, OFlags, open},
    process::{self, Pid, Signal, WaitId, WaitIdOptions},
    pty,
    termios::{Winsize, tcgetpgrp, tcsetwinsize},
};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::BorrowedFd,
        unix::{
            fs::MetadataExt,
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use zeroize::Zeroizing;

const MAX_TERMINALS: usize = 16;
const HISTORY: usize = 256 * 1024;
const READ_LIMIT: usize = 64 * 1024;
const INPUT_LIMIT: usize = 16 * 1024;
const QUEUE_LIMIT: usize = 16;

fn size(columns: u16, rows: u16) -> Result<Winsize> {
    if !(1..=1000).contains(&columns) || !(1..=1000).contains(&rows) {
        return Err(Error::invalid(
            "Rows and columns must be between 1 and 1000",
        ));
    }
    Ok(Winsize {
        ws_col: columns,
        ws_row: rows,
        ws_xpixel: 0,
        ws_ypixel: 0,
    })
}

fn ended() -> Error {
    Error::conflict("terminal_exited", "This terminal has exited")
}

fn unavailable() -> Error {
    Error::conflict(
        "terminal_unavailable",
        "Cannot open or control this local terminal",
    )
}

// A fixed ring indexed by the absolute byte offset. Never split, normalize or
// decode UTF-8 here; a terminal can emit arbitrary bytes, including NULs.
struct History {
    info: Terminal,
    bytes: Zeroizing<Vec<u8>>,
}

impl History {
    fn append(&mut self, data: &[u8]) {
        let index = (self.info.cursor % HISTORY as u64) as usize;
        let first = data.len().min(HISTORY - index);
        self.bytes[index..index + first].copy_from_slice(&data[..first]);
        self.bytes[..data.len() - first].copy_from_slice(&data[first..]);
        self.info.cursor += data.len() as u64;
        self.info.first_cursor = self.info.cursor.saturating_sub(HISTORY as u64);
    }

    fn read(&self, query: &ReadTerminal) -> Result<TerminalOutput> {
        let limit = query.limit.unwrap_or(READ_LIMIT as u32) as usize;
        if !(1..=READ_LIMIT).contains(&limit) || query.cursor > self.info.cursor {
            return Err(Error::invalid("Invalid terminal cursor or read limit"));
        }
        let start = query.cursor.max(self.info.first_cursor);
        let len = ((self.info.cursor - start) as usize).min(limit);
        let index = (start % HISTORY as u64) as usize;
        let first = len.min(HISTORY - index);
        let mut chunk = Zeroizing::new(Vec::with_capacity(len));
        chunk.extend_from_slice(&self.bytes[index..index + first]);
        chunk.extend_from_slice(&self.bytes[..len - first]);
        Ok(TerminalOutput {
            terminal: self.info.clone(),
            start_cursor: start,
            next_cursor: start + len as u64,
            truncated: start != query.cursor,
            data_base64: STANDARD.encode(&*chunk),
        })
    }
}

#[derive(Default)]
pub(crate) struct Registry(Mutex<BTreeMap<String, Arc<Session>>>);

impl Registry {
    fn sessions(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Session>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn running(&self) -> bool {
        self.sessions()
            .values()
            .any(|s| s.shared.history().info.running)
    }

    pub(crate) fn shutdown(&self) {
        let sessions = std::mem::take(&mut *self.sessions());
        for session in sessions.values() {
            session.stop();
        }
        drop(sessions);
    }
}

/// The session pins an initial checkout identity. Shells can change directory,
/// so this is coordination for managed writers, never a security boundary.
pub(crate) fn overlaps(app: &App, folder: &Path) -> crate::Result<bool> {
    for session in app.terminals.sessions().values() {
        if !session.shared.history().info.running {
            continue;
        }
        if folder.starts_with(&session.cwd) || session.cwd.starts_with(folder) {
            return Ok(true);
        }
        if folder.exists() {
            if threads::identity(folder)? == session.identity {
                return Ok(true);
            }
            if session.cwd.exists()
                && crate::sandbox::overlaps(folder, &session.cwd).map_err(|_| unavailable())?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

// The API serializes mutations through the database lock. Input becomes
// eligible for delivery only after its Ack and request fingerprint commit.
pub(crate) enum Effect {
    Open(Session),
    Input(String, Zeroizing<Vec<u8>>),
    Close(String),
    Revoke(String),
    Rebind(String),
}

impl Effect {
    pub(crate) fn run(self, app: &Arc<App>) {
        let mut sessions = app.terminals.sessions();
        match self {
            Self::Open(session) => {
                if !app.shutdown.is_cancelled() {
                    let id = session.shared.history().info.terminal_id.clone();
                    sessions.insert(id, Arc::new(session));
                }
            }
            Self::Input(id, data) => {
                if let Some(session) = sessions.get(&id) {
                    // Do not retain input if an exit raced the Ack commit.
                    let history = session.shared.history();
                    if history.info.running {
                        session.shared.queue().push_back(data);
                        session.wake();
                    }
                }
            }
            Self::Close(id) => {
                sessions.remove(&id);
            }
            Self::Revoke(client) => sessions.retain(|_, s| s.client != client),
            Self::Rebind(project) => sessions.retain(|_, s| s.project != project),
        }
    }
}

impl Call<'_> {
    pub(crate) fn terminal_effect(&mut self, effect: Effect) {
        self.effect = Some(threads::Effect::Terminal(Box::new(effect)));
    }

    pub(crate) fn terminal_open(&mut self, p: OpenTerminal) -> Result<Terminal> {
        let dimensions = size(p.columns, p.rows)?;
        let cwd = checkout::resolve(self, &p.project_id, p.thread_id.as_deref(), false)?;
        for t in self.db.list::<lil_code_protocol::Thread>("thread")? {
            if t.owner_id == self.db.id()
                && t.status.active()
                && t.access == lil_code_protocol::Access::Edit
            {
                let folder = self
                    .db
                    .local::<String>("checkout", &t.thread_id)?
                    .ok_or_else(threads::busy)?;
                let folder = Path::new(&folder);
                if folder.exists() && crate::sandbox::overlaps(folder, &cwd).unwrap_or(true) {
                    return Err(threads::busy());
                }
            }
        }
        let (kind, id) = match p.thread_id.as_deref() {
            Some(id) => ("checkoutIdentity", id),
            None => ("bindingIdentity", p.project_id.as_str()),
        };
        let expected = self
            .db
            .local::<(u64, u64)>(kind, id)?
            .ok_or_else(unavailable)?;
        if self.app.terminals.sessions().len() >= MAX_TERMINALS {
            return Err(Error::conflict(
                "terminal_limit",
                "Close a terminal to free a slot",
            ));
        }
        let info = Terminal {
            terminal_id: uid(),
            project_id: p.project_id,
            thread_id: p.thread_id,
            columns: p.columns,
            rows: p.rows,
            running: true,
            exit_code: None,
            exit_signal: None,
            first_cursor: 0,
            cursor: 0,
        };
        let session = Session::start(
            &cwd,
            expected,
            dimensions,
            info.clone(),
            &self.grant.client_id,
        )
        .map_err(|_| unavailable())?;
        self.terminal_effect(Effect::Open(session));
        Ok(info)
    }

    pub(crate) fn terminal_list(&self, p: ListTerminals) -> Result<Terminals> {
        if p.project_id
            .as_deref()
            .is_some_and(|id| !self.grant.permits(id))
        {
            return Err(Error::forbidden());
        }
        let terminals = self
            .app
            .terminals
            .sessions()
            .values()
            .filter(|s| {
                s.visible(self.grant) && p.project_id.as_ref().is_none_or(|id| *id == s.project)
            })
            .map(|s| s.shared.history().info.clone())
            .collect();
        Ok(Terminals { terminals })
    }

    fn with_terminal<T>(
        &self,
        id: &str,
        write: bool,
        op: impl FnOnce(&Session) -> Result<T>,
    ) -> Result<T> {
        let session = self
            .app
            .terminals
            .sessions()
            .get(id)
            .filter(|s| s.visible(self.grant))
            .cloned()
            .ok_or_else(Error::missing)?;
        if write {
            if !session.shared.history().info.running {
                return Err(ended());
            }
            let cwd = checkout::resolve(self, &session.project, session.thread.as_deref(), false)?;
            if threads::identity(&cwd)? != session.identity {
                return Err(unavailable());
            }
        }
        op(&session)
    }

    pub(crate) fn terminal_read(&self, p: ReadTerminal) -> Result<TerminalOutput> {
        self.with_terminal(&p.terminal_id, false, |s| s.shared.history().read(&p))
    }

    pub(crate) fn terminal_input(&mut self, p: TerminalInput) -> Result<Ack> {
        let encoded = Zeroizing::new(p.data_base64);
        let bad = || Error::invalid("Send 1 to 16384 bytes of standard base64 terminal input");
        if encoded.is_empty() || encoded.len() > INPUT_LIMIT.div_ceil(3) * 4 {
            return Err(bad());
        }
        let data = Zeroizing::new(STANDARD.decode(encoded.as_bytes()).map_err(|_| bad())?);
        if data.len() > INPUT_LIMIT {
            return Err(bad());
        }
        self.with_terminal(&p.terminal_id, true, |s| {
            if s.shared.queue().len() >= QUEUE_LIMIT {
                return Err(Error::conflict(
                    "terminal_busy",
                    "Retry when terminal input drains",
                ));
            }
            Ok(())
        })?;
        self.terminal_effect(Effect::Input(p.terminal_id, data));
        Ok(Ack { ok: true })
    }

    pub(crate) fn terminal_resize(&self, p: ResizeTerminal) -> Result<Ack> {
        let dimensions = size(p.columns, p.rows)?;
        self.with_terminal(&p.terminal_id, true, |s| {
            tcsetwinsize(&*s.master.upgrade().ok_or_else(ended)?, dimensions)
                .map_err(|_| unavailable())?;
            let mut state = s.shared.history();
            state.info.columns = p.columns;
            state.info.rows = p.rows;
            Ok(Ack { ok: true })
        })
    }

    pub(crate) fn terminal_close(&mut self, p: CloseTerminal) -> Result<Ack> {
        self.with_terminal(&p.terminal_id, false, |_| Ok(()))?;
        self.terminal_effect(Effect::Close(p.terminal_id));
        Ok(Ack { ok: true })
    }
}

type Input = Zeroizing<Vec<u8>>;
struct Shared {
    history: Mutex<History>,
    input: Mutex<VecDeque<Input>>,
    stop: AtomicBool,
}

impl Shared {
    fn history(&self) -> MutexGuard<'_, History> {
        self.history.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn queue(&self) -> MutexGuard<'_, VecDeque<Input>> {
        self.input.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) struct Session {
    client: String,
    project: String,
    thread: Option<String>,
    cwd: PathBuf,
    identity: (u64, u64),
    shared: Arc<Shared>,
    master: std::sync::Weak<File>,
    task: Option<JoinHandle<()>>,
}

impl Session {
    fn visible(&self, grant: &Grant) -> bool {
        grant.permits(&self.project) && (grant.allows("admin") || self.client == grant.client_id)
    }

    fn start(
        cwd: &Path,
        expected: (u64, u64),
        dimensions: Winsize,
        info: Terminal,
        client: &str,
    ) -> io::Result<Self> {
        let dir = open(
            cwd,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        let dir = File::from(dir);
        let meta = dir.metadata()?;
        let identity = (meta.dev(), meta.ino());
        if identity != expected {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let project = info.project_id.clone();
        let thread = info.thread_id.clone();
        let shared = Arc::new(Shared {
            history: Mutex::new(History {
                info,
                bytes: Zeroizing::new(vec![0; HISTORY]),
            }),
            input: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let shell = Shell::spawn(dir, dimensions)?;
        let master = Arc::downgrade(shell.master.as_ref().expect("live PTY"));
        let io = shared.clone();
        let task = thread::Builder::new()
            .name("lil-code-pty".into())
            .spawn(move || shell.serve(&io))?;
        Ok(Self {
            client: client.into(),
            project,
            thread,
            cwd: cwd.to_owned(),
            identity,
            shared,
            master,
            task: Some(task),
        })
    }

    fn wake(&self) {
        if let Some(task) = &self.task {
            task.thread().unpark()
        }
    }

    fn stop(&self) {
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

// Job-control shells can start background commands in distinct process
// groups. Inspect only this shell's direct children, never the host's process
// list. Unused slots stay zero on platforms returning a partial list.
#[cfg(target_os = "macos")]
fn jobs(leader: Pid) -> Vec<Pid> {
    let mut ids = [0_i32; 1024];
    // SAFETY: the kernel writes at most the byte length of this initialized
    // pid_t array. The parent is our live (or unreaped) child.
    let count = unsafe {
        libc::proc_listchildpids(
            leader.as_raw_pid(),
            ids.as_mut_ptr().cast(),
            std::mem::size_of_val(&ids) as libc::c_int,
        )
    };
    if count <= 0 {
        return Vec::new();
    }
    ids.into_iter()
        .filter(|id| *id > 1)
        .filter_map(Pid::from_raw)
        .collect()
}

#[cfg(target_os = "linux")]
fn jobs(leader: Pid) -> Vec<Pid> {
    let pid = leader.as_raw_pid();
    std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
        .unwrap_or_default()
        .split_whitespace()
        .take(1024)
        .filter_map(|id| id.parse::<i32>().ok())
        .filter(|id| *id > 1)
        .filter_map(Pid::from_raw)
        .collect()
}

struct Shell {
    child: Option<Child>,
    master: Option<Arc<File>>,
}

impl Shell {
    fn spawn(dir: File, dimensions: Winsize) -> io::Result<Self> {
        // Both sides start close-on-exec, even during concurrent provider spawns.
        let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY;
        let master = open("/dev/ptmx", flags, Mode::empty())?;
        pty::grantpt(&master)?;
        pty::unlockpt(&master)?;
        let name = pty::ptsname(&master, Vec::new())?;
        let slave = open(name, flags | OFlags::NOFOLLOW, Mode::empty())?;
        tcsetwinsize(&slave, dimensions)?;
        rustix::io::ioctl_fionbio(&master, true)?;
        let mut shell = Command::new("/bin/sh");
        shell
            .args(["-i", "+m"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", "/dev/null")
            .env("HISTFILE", "/dev/null")
            .env("TERM", "xterm-256color")
            .env("SHELL", "/bin/sh")
            .env("PS1", "$ ")
            .stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave);
        // SAFETY: only child-side descriptor/session syscalls run between fork
        // and exec. Command has already installed the PTY slave on fd 0.
        unsafe {
            shell.pre_exec(move || {
                process::fchdir(&dir)?;
                process::setsid()?;
                process::ioctl_tiocsctty(BorrowedFd::borrow_raw(0))?;
                Ok(())
            });
        }
        Ok(Self {
            child: Some(shell.spawn()?),
            master: Some(Arc::new(File::from(master))),
        })
    }

    fn serve(mut self, shared: &Shared) {
        let mut pending: Option<(Input, usize)> = None;
        let pid = Pid::from_child(self.child.as_ref().expect("child before reap"));
        let flags = WaitIdOptions::NOHANG | WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
        let mut buf = Zeroizing::new([0; 8192]);
        let mut backoff_ms = 1;
        while !shared.stop.load(Ordering::Acquire) {
            let mut progress = self.drain(shared, &mut buf);
            match process::waitid(WaitId::Pid(pid), flags) {
                Ok(Some(_)) => break,
                Err(rustix::io::Errno::INTR) | Ok(None) => {}
                Err(_) => break,
            }
            if pending.is_none() {
                pending = shared.queue().pop_front().map(|data| (data, 0));
            }
            if let Some((data, offset)) = &mut pending {
                match self
                    .master
                    .as_deref()
                    .expect("live PTY")
                    .write(&data[*offset..])
                {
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
        self.drain(shared, &mut buf);
        let status = self.finish();
        let mut history = shared.history();
        history.info.running = false;
        history.info.exit_code = status.and_then(|s| s.code());
        history.info.exit_signal = status.and_then(|s| s.signal());
        shared.queue().clear();
    }

    // Bound each pass so an endless producer cannot starve stop or input.
    fn drain(&self, shared: &Shared, buf: &mut [u8; 8192]) -> bool {
        let mut progress = false;
        for _ in 0..16 {
            match self.master.as_deref().expect("live PTY").read(buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    shared.history().append(&buf[..n]);
                    progress = true;
                }
            }
        }
        progress
    }

    fn finish(&mut self) -> Option<ExitStatus> {
        let mut child = self.child.take()?;
        let leader = Pid::from_child(&child);
        // WNOWAIT reserves our child's PID until its session has been
        // cleaned up. Only signal groups still belonging to this session.
        for job in jobs(leader) {
            if let Ok(group) = process::getpgid(Some(job))
                && group != leader
                && group != Pid::INIT
                && process::getsid(Some(job)) == Ok(leader)
            {
                let _ = process::kill_process_group(group, Signal::KILL);
            }
        }
        if let Ok(foreground) = tcgetpgrp(self.master.as_deref().expect("live PTY"))
            && foreground != leader
            && foreground != Pid::INIT
            && process::getsid(Some(foreground)) == Ok(leader)
        {
            let _ = process::kill_process_group(foreground, Signal::KILL);
        }
        if leader != Pid::INIT {
            // Allow a graceful hangup before forcing the shell group down.
            let _ = process::kill_process_group(leader, Signal::HUP);
            // Darwin can wait for the PTY master to close during exit.
            drop(self.master.take());
            let flags = WaitIdOptions::NOHANG | WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
            for _ in 0..10 {
                if !matches!(process::waitid(WaitId::Pid(leader), flags), Ok(None)) {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            if process::kill_process_group(leader, Signal::KILL).is_err() {
                let _ = child.kill();
            }
        }
        child.wait().ok()
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // Also covers thread creation failure and unwinding.
        self.finish();
    }
}
