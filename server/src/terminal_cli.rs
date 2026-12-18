//! A terminal frontend using only the public API. The host shell survives
//! detach, client disconnect and this process exiting.
use crate::Client;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use clap::Subcommand;
use lil_code_protocol::{
    Ack, OpenTerminal, ReadTerminal, ResizeTerminal, Terminal, TerminalInput, TerminalOutput,
};
use rustix::{
    fs::{Mode, OFlags, fstat, open},
    termios::{self, OptionalActions, QueueSelector, Termios},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::{self, IsTerminal, Read, Write},
    time::Duration,
};
use tokio::{
    io::{Interest, unix::AsyncFd},
    signal::unix::{SignalKind, signal},
    time::{sleep, timeout},
};
use zeroize::{Zeroize, Zeroizing};

#[derive(Subcommand)]
pub(crate) enum TerminalCommand {
    /// Reattach to a terminal without starting a shell. Ctrl-] detaches.
    Attach {
        terminal_id: String,
        /// Replay from this byte offset. By default replay available output.
        #[arg(long, default_value_t = 0)]
        cursor: u64,
    },
    /// Start an unsandboxed shell as the host user in a trusted project.
    Open {
        project_id: String,
        /// Use this thread's local checkout instead of the project directory.
        #[arg(long)]
        thread_id: Option<String>,
    },
}

const DETACH: u8 = 0x1d;
const TIMEOUT: Duration = Duration::from_secs(5);
const READ_LIMIT: u32 = 65536;
const MAX_RESPONSE: usize = 128 * 1024;

struct Tty {
    fd: AsyncFd<File>,
    original: Option<Termios>,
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
        // SAFETY: AsyncFd exclusively owns this File. Its descriptor is
        // stable until deregistration and is never replaced or closed here.
        let fd = unsafe { AsyncFd::register(File::from(file)) }?;
        let original = termios::tcgetattr(fd.get_ref())?;
        let mut raw = original.clone();
        raw.make_raw();
        let tty = Self {
            fd,
            original: Some(original),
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

    fn size(&self) -> Result<(u16, u16)> {
        let size = termios::tcgetwinsize(self.fd.get_ref())?;
        let dim = |n: u16, fallback| if n == 0 { fallback } else { n.min(1000) };
        Ok((dim(size.ws_col, 80), dim(size.ws_row, 24)))
    }

    async fn input(&self, buf: &mut [u8]) -> io::Result<usize> {
        self.fd
            .async_io(Interest::READABLE, |mut file| file.read(buf))
            .await
    }

    async fn output(&self, mut bytes: &[u8]) -> Result<()> {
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

fn request_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Client {
    pub(crate) async fn terminal(
        &self,
        command: TerminalCommand,
        prefix: &'static str,
    ) -> Result<()> {
        // Install cancellation handlers before changing local termios. The raw
        // Ctrl-C and Ctrl-Z bytes still reach the host PTY as normal input.
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut hangup = signal(SignalKind::hangup())?;
        let mut quit = signal(SignalKind::quit())?;
        let mut suspend = signal(SignalKind::from_raw(libc::SIGTSTP))?;
        let mut tty = Tty::enter()?;
        let result = tokio::select! {
            r = self.interact(&tty, command,prefix) => r,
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

    // Use the existing authenticated loopback transport with a stricter size
    // and time budget. Never render HTTP bodies or credentials on errors.
    async fn terminal_call<T: DeserializeOwned>(
        &self,
        method: &'static str,
        params: &impl Serialize,
    ) -> Result<T> {
        let mut response = self
            .http
            .post(format!("http://{}/v1/terminal.{method}", self.address))
            .bearer_auth(&*self.token)
            .timeout(TIMEOUT)
            .json(params)
            .send()
            .await
            .context("Could not reach the terminal server")?;
        let status = response.status();
        ensure!(
            status.is_success(),
            "terminal.{method} failed (HTTP {})",
            status.as_u16()
        );
        let mut body = Zeroizing::new(Vec::new());
        while let Some(part) = response.chunk().await? {
            ensure!(
                part.len() <= MAX_RESPONSE - body.len(),
                "Terminal response exceeds limit"
            );
            body.extend_from_slice(&part);
        }
        serde_json::from_slice(&body).map_err(|_| anyhow::anyhow!("Invalid terminal response"))
    }

    async fn interact(
        &self,
        tty: &Tty,
        command: TerminalCommand,
        prefix: &'static str,
    ) -> Result<()> {
        let mut resize = signal(SignalKind::window_change())?;
        let (columns, rows) = tty.size()?;
        let (id, mut cursor) = match command {
            TerminalCommand::Attach {
                terminal_id,
                cursor,
            } => (terminal_id, cursor),
            TerminalCommand::Open {
                project_id,
                thread_id,
            } => {
                ensure!(
                    project_id.len() <= 128 && thread_id.as_ref().is_none_or(|id| id.len() <= 128),
                    "Project and thread identifiers must fit in 128 bytes"
                );
                let opened: Terminal = self
                    .terminal_call(
                        "open",
                        &OpenTerminal {
                            request_id: request_id(),
                            project_id,
                            thread_id,
                            columns,
                            rows,
                        },
                    )
                    .await?;
                (opened.terminal_id, 0)
            }
        };
        // The identifier appears in a terminal status line and a copyable
        // command. Do not render arbitrary text from a peer as a shell word.
        ensure!(
            id.len() <= 128
                && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                && id != *self.token,
            "Invalid terminal identifier"
        );

        let mut input = Zeroizing::new([0u8; 4096]);
        let mut previous_size = None;
        let mut idle_ms = 10;
        loop {
            let frame: TerminalOutput = self
                .terminal_call(
                    "read",
                    &ReadTerminal {
                        terminal_id: id.clone(),
                        cursor,
                        limit: Some(READ_LIMIT),
                    },
                )
                .await?;
            let state = &frame.terminal;
            let encoded = Zeroizing::new(frame.data_base64);
            let bytes = Zeroizing::new(
                STANDARD
                    .decode(encoded.as_bytes())
                    .context("Invalid terminal bytes")?,
            );
            ensure!(
                state.terminal_id == id
                    && frame.start_cursor == cursor.max(state.first_cursor)
                    && frame.truncated == (frame.start_cursor > cursor)
                    && bytes.len() <= READ_LIMIT as usize
                    && frame.start_cursor.checked_add(bytes.len() as u64)
                        == Some(frame.next_cursor)
                    && frame.next_cursor <= state.cursor
                    && (frame.next_cursor == state.cursor || !bytes.is_empty()),
                "Invalid terminal replay cursor"
            );
            if previous_size.is_none() {
                tty.output(format!("Terminal {id}  (Ctrl-] to detach)\r\n").as_bytes())
                    .await?;
                previous_size = Some((state.columns, state.rows));
            }
            if frame.truncated {
                tty.output(b"\r\n[Earlier terminal output expired]\r\n")
                    .await?;
            }
            tty.output(&bytes).await?;
            cursor = frame.next_cursor;
            if !state.running {
                if cursor < state.cursor {
                    continue;
                }
                let status = match (state.exit_code, state.exit_signal) {
                    (Some(code), _) => format!("exit {code}"),
                    (_, Some(sig)) => format!("signal {sig}"),
                    _ => "exited".into(),
                };
                tty.output(format!("\r\n[Terminal {status}]\r\n").as_bytes())
                    .await?;
                return Ok(());
            }

            let (columns, rows) = tty.size()?;
            if previous_size != Some((columns, rows)) {
                let ack: Ack = self
                    .terminal_call(
                        "resize",
                        &ResizeTerminal {
                            request_id: request_id(),
                            terminal_id: id.clone(),
                            columns,
                            rows,
                        },
                    )
                    .await?;
                ensure!(ack.ok, "Terminal resize rejected");
                previous_size = Some((columns, rows));
            }

            // At most one bounded HTTP request is in flight. Poll quickly on
            // activity, then back off for idle sessions. A single raw read
            // becomes one idempotent input request, never echoed locally.
            if !bytes.is_empty() {
                idle_ms = 10;
            }
            let delay_ms = if cursor < state.cursor { 0 } else { idle_ms };
            tokio::select! {
                count = tty.input(&mut *input) => {
                    let n = count?;
                    let end = input[..n].iter().position(|b| *b == DETACH).unwrap_or(n);
                    if end != 0 {
                        let mut p = TerminalInput {
                            request_id: request_id(), terminal_id: id.clone(),
                            data_base64: STANDARD.encode(&input[..end]),
                        };
                        input.zeroize();
                        let result: Result<Ack> = self.terminal_call("input", &p).await;
                        p.data_base64.zeroize();
                        ensure!(result?.ok, "Terminal input rejected");
                    }
                    if n == 0 || end < n {
                        tty.output(format!("\r\nDetached. Resume with {prefix} terminal attach {id} --cursor {cursor}\r\n").as_bytes()).await?;
                        return Ok(());
                    }
                    idle_ms = 10;
                }
                _ = resize.recv() => {}
                _ = sleep(Duration::from_millis(delay_ms)) => {
                    idle_ms = (idle_ms * 2).min(100);
                }
            }
        }
    }
}
