//! The local terminal owns the raw-mode guard and a private nonblocking fd.
use super::TIMEOUT;
use anyhow::{Context, Result, ensure};
use rustix::{
    fs::{Mode, OFlags, fstat, open},
    termios::{self, OptionalActions, QueueSelector, Termios},
};
use std::{
    fs::File,
    io::{self, IsTerminal, Read, Write},
    time::Duration,
};
use tokio::{
    io::{Interest, unix::AsyncFd},
    signal::unix::{Signal, SignalKind, signal},
    time::{sleep, timeout},
};

pub(super) enum Event {
    Input(usize),
    Resize,
    Poll,
}

pub(super) struct Tty {
    fd: AsyncFd<File>,
    original: Option<Termios>,
    resize: Signal,
}

/// Restore terminal settings before propagating any interaction error.
/// Drop also restores them if the future is cancelled.
pub(super) async fn run(interact: impl AsyncFnOnce(&mut Tty) -> Result<()>) -> Result<()> {
    // Install cancellation handlers before changing local termios. The raw
    // Ctrl-C and Ctrl-Z bytes still reach the host PTY as normal input.
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let mut quit = signal(SignalKind::quit())?;
    let mut suspend = signal(SignalKind::from_raw(libc::SIGTSTP))?;
    let mut tty = Tty::enter()?;
    let result = tokio::select! {
        result = interact(&mut tty) => result,
        _ = terminate.recv() => Ok(()),
        _ = interrupt.recv() => Ok(()),
        _ = hangup.recv() => Ok(()),
        _ = quit.recv() => Ok(()),
        _ = suspend.recv() => Ok(()),
    };
    tty.restore()
        .context("Could not restore local terminal settings")?;
    result
}

impl Tty {
    fn enter() -> Result<Self> {
        let (stdin, stdout) = (io::stdin(), io::stdout());
        ensure!(
            stdin.is_terminal() && stdout.is_terminal(),
            "Terminal commands require an interactive stdin and stdout"
        );
        // Reopen the same terminal so O_NONBLOCK cannot affect the invoking
        // shell's shared file description. Never silently substitute /dev/tty.
        let file = open(
            termios::ttyname(&stdin, Vec::new())?,
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        let device = fstat(&file)?.st_rdev;
        ensure!(
            fstat(&stdin)?.st_rdev == device && fstat(&stdout)?.st_rdev == device,
            "Use the same terminal for input and output"
        );
        if let Ok(group) = termios::tcgetpgrp(&file) {
            ensure!(
                group == rustix::process::getpgrp(),
                "Use a foreground terminal"
            );
        }
        #[expect(
            unsafe_code,
            reason = "register the owned, nonblocking terminal descriptor"
        )]
        // SAFETY: AsyncFd exclusively owns this File. Its descriptor is
        // stable until deregistration and is never replaced or closed here.
        let fd = unsafe { AsyncFd::register(File::from(file)) }?;
        let original = termios::tcgetattr(fd.get_ref())?;
        let mut raw = original.clone();
        raw.make_raw();
        let tty = Self {
            fd,
            original: Some(original),
            resize: signal(SignalKind::window_change())?,
        };
        termios::tcsetattr(tty.fd.get_ref(), OptionalActions::Now, &raw)?;
        Ok(tty)
    }

    fn restore(&mut self) -> Result<()> {
        if let Some(original) = self.original.as_ref() {
            // Never leave keystrokes queued for the user's parent shell.
            let _ = termios::tcflush(self.fd.get_ref(), QueueSelector::IFlush);
            termios::tcsetattr(self.fd.get_ref(), OptionalActions::Now, original)?;
            self.original = None;
        }
        Ok(())
    }

    pub(super) fn size(&self) -> Result<(u16, u16)> {
        let size = termios::tcgetwinsize(self.fd.get_ref())?;
        let dim = |n: u16, fallback| if n == 0 { fallback } else { n.min(1000) };
        Ok((dim(size.ws_col, 80), dim(size.ws_row, 24)))
    }

    pub(super) async fn wait(&mut self, input: &mut [u8], delay: Duration) -> io::Result<Event> {
        tokio::select! {
            count = self.fd.async_io(Interest::READABLE, |mut file| file.read(input)) => {
                count.map(Event::Input)
            }
            _ = self.resize.recv() => Ok(Event::Resize),
            _ = sleep(delay) => Ok(Event::Poll),
        }
    }

    pub(super) async fn output(&self, mut bytes: &[u8]) -> Result<()> {
        timeout(TIMEOUT, async {
            while !bytes.is_empty() {
                let n = self
                    .fd
                    .async_io(Interest::WRITABLE, |mut file| file.write(bytes))
                    .await?;
                ensure!(n > 0, "Local terminal closed");
                bytes = &bytes[n..];
            }
            Ok(())
        })
        .await
        .context("Local terminal stopped accepting output")?
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}
