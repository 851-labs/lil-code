//! Unix PTY ownership and process cleanup. Only the I/O thread holds a
//! long-lived master descriptor, so retained sessions cannot delay hangup.
use crate::{Error, Result};
use rustix::{
    fs::{Mode, OFlags, open},
    process::{self, Pid, Signal, WaitId, WaitIdOptions},
    pty,
    termios::{Winsize, tcgetpgrp, tcsetwinsize},
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::BorrowedFd,
        unix::{fs::MetadataExt, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, ExitStatus},
    sync::{Arc, Weak},
    thread,
    time::Duration,
};

/// A validated terminal size in character cells.
#[derive(Clone, Copy)]
pub struct Size(Winsize);

impl Size {
    /// Both dimensions must be between 1 and 1000, inclusive.
    pub fn new(columns: u16, rows: u16) -> Result<Self> {
        if !(1..=1000).contains(&columns) || !(1..=1000).contains(&rows) {
            return Err(Error::InvalidSize);
        }
        Ok(Self(Winsize {
            ws_col: columns,
            ws_row: rows,
            ws_xpixel: 0,
            ws_ypixel: 0,
        }))
    }

    pub(super) fn cells(self) -> (u16, u16) {
        (self.0.ws_col, self.0.ws_row)
    }
}

pub(super) struct Window(Weak<File>);

impl Window {
    pub(super) fn resize(&self, dimensions: Size) -> Result<()> {
        let master = self.0.upgrade().ok_or(Error::Exited)?;
        tcsetwinsize(&*master, dimensions.0).map_err(|_| Error::Unavailable)
    }
}

pub(super) struct Shell {
    child: Child,
    // Taking the master starts finalization. Drop is a no-op after that.
    master: Option<Arc<File>>,
}

impl Shell {
    pub(super) fn spawn(
        cwd: &Path,
        expected: (u64, u64),
        dimensions: Size,
    ) -> io::Result<(Self, Window)> {
        // Pin the validated directory until the child switches into it.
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
        // Both sides start close-on-exec, even during concurrent provider spawns.
        let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY;
        let master = open("/dev/ptmx", flags, Mode::empty())?;
        pty::grantpt(&master)?;
        pty::unlockpt(&master)?;
        let name = pty::ptsname(&master, Vec::new())?;
        let slave = open(name, flags | OFlags::NOFOLLOW, Mode::empty())?;
        tcsetwinsize(&slave, dimensions.0)?;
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
        #[expect(
            unsafe_code,
            reason = "Command::pre_exec sets up the controlling terminal after fork"
        )]
        // SAFETY: only async-signal-safe descriptor and session syscalls run
        // between fork and exec. Command has installed the PTY slave on fd 0,
        // which stays open for the duration of the borrowed descriptor.
        unsafe {
            shell.pre_exec(move || {
                process::fchdir(&dir)?;
                process::setsid()?;
                process::ioctl_tiocsctty(BorrowedFd::borrow_raw(0))?;
                Ok(())
            });
        }
        let child = shell.spawn()?;
        let master = Arc::new(File::from(master));
        let window = Window(Arc::downgrade(&master));
        Ok((
            Self {
                child,
                master: Some(master),
            },
            window,
        ))
    }

    fn master(&self) -> io::Result<&File> {
        self.master
            .as_deref()
            .ok_or(io::ErrorKind::BrokenPipe.into())
    }

    pub(super) fn read(&self, data: &mut [u8]) -> io::Result<usize> {
        self.master()?.read(data)
    }

    pub(super) fn write(&self, data: &[u8]) -> io::Result<usize> {
        self.master()?.write(data)
    }

    pub(super) fn running(&self) -> bool {
        let leader = Pid::from_child(&self.child);
        matches!(poll_exit(leader), Err(rustix::io::Errno::INTR) | Ok(None))
    }

    pub(super) fn finish(mut self) -> Option<ExitStatus> {
        self.reap()
    }

    fn reap(&mut self) -> Option<ExitStatus> {
        let master = self.master.take()?;
        let leader = Pid::from_child(&self.child);
        terminate_jobs(leader, &master);
        if leader != Pid::INIT {
            // Allow a graceful hangup before forcing the shell group down.
            let _ = process::kill_process_group(leader, Signal::HUP);
            // Darwin can wait for the PTY master to close during exit.
            drop(master);
            for _ in 0..10 {
                if !matches!(poll_exit(leader), Ok(None)) {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            if process::kill_process_group(leader, Signal::KILL).is_err() {
                let _ = self.child.kill();
            }
        }
        self.child.wait().ok()
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // Also covers thread creation failure and unwinding.
        let _ = self.reap();
    }
}

fn poll_exit(leader: Pid) -> rustix::io::Result<Option<process::WaitIdStatus>> {
    let flags = WaitIdOptions::NOHANG | WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
    process::waitid(WaitId::Pid(leader), flags)
}

fn terminate_jobs(leader: Pid, master: &File) {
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
    if let Ok(foreground) = tcgetpgrp(master)
        && foreground != leader
        && foreground != Pid::INIT
        && process::getsid(Some(foreground)) == Ok(leader)
    {
        let _ = process::kill_process_group(foreground, Signal::KILL);
    }
}

// Job-control shells can start background commands in distinct process
// groups. Inspect only this shell's direct children, never the host's process
// list. Unused slots stay zero on platforms returning a partial list.
#[cfg(target_os = "macos")]
fn jobs(leader: Pid) -> Vec<Pid> {
    let mut ids = [0_i32; 1024];
    #[expect(
        unsafe_code,
        reason = "Darwin provides child enumeration through libproc"
    )]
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
