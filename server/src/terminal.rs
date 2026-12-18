//! A terminal frontend using only the public API. The host shell survives
//! detach, client disconnect and this process exiting.

mod session;
mod tty;

use anyhow::Result;
use clap::Subcommand;
use lil_code_client::Client;
use lil_code_protocol::Terminal;
use session::{Frame, Session};
use std::time::Duration;
use tty::{Event, Tty};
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

impl TerminalCommand {
    pub(crate) async fn execute(self, client: Client, prefix: &'static str) -> Result<()> {
        tty::run(async move |tty| {
            let session = Session::connect(client, self, tty.size()?).await?;
            interact(session, tty, prefix).await
        })
        .await
    }
}

// Keep at most one bounded request in flight. A resize wakes the poller
// immediately, and idle polling backs off from 10 ms to 100 ms.
async fn interact(mut session: Session, tty: &mut Tty, prefix: &str) -> Result<()> {
    let mut input = Zeroizing::new([0u8; 4096]);
    let mut remote_size = None;
    let mut idle_ms = 10;
    loop {
        let frame = session.read().await?;
        if remote_size.is_none() {
            let title = format!("Terminal {}  (Ctrl-] to detach)\r\n", session.id);
            tty.output(title.as_bytes()).await?;
            remote_size = Some((frame.terminal.columns, frame.terminal.rows));
        }
        if !frame.bytes.is_empty() {
            idle_ms = 10;
        }
        let state = display(tty, frame).await?;
        let pending = session.cursor < state.cursor;
        if !state.running {
            if pending {
                continue;
            }
            return report_exit(tty, &state).await;
        }

        let size = tty.size()?;
        if remote_size != Some(size) {
            session.resize(size).await?;
            remote_size = Some(size);
        }

        let delay = Duration::from_millis(if pending { 0 } else { idle_ms });
        match tty.wait(&mut *input, delay).await? {
            Event::Input(n) => {
                if forward_input(&session, &mut input[..n]).await? {
                    let message = format!(
                        "\r\nDetached. Resume with {prefix} terminal attach {} --cursor {}\r\n",
                        session.id, session.cursor
                    );
                    return tty.output(message.as_bytes()).await;
                }
                idle_ms = 10;
            }
            Event::Resize => {}
            Event::Poll => idle_ms = (idle_ms * 2).min(100),
        }
    }
}

// One raw read becomes one input request at most. EOF and Ctrl-] detach.
// Discard any bytes following Ctrl-] in the same read.
async fn forward_input(session: &Session, input: &mut [u8]) -> Result<bool> {
    let end = input
        .iter()
        .position(|b| *b == DETACH)
        .unwrap_or(input.len());
    let detach = input.is_empty() || end < input.len();
    input[end..].zeroize();
    if end != 0 {
        session.input(&mut input[..end]).await?;
    }
    Ok(detach)
}

async fn display(tty: &Tty, frame: Frame) -> Result<Terminal> {
    if frame.truncated {
        tty.output(b"\r\n[Earlier terminal output expired]\r\n")
            .await?;
    }
    tty.output(&frame.bytes).await?;
    Ok(frame.terminal)
}

async fn report_exit(tty: &Tty, state: &Terminal) -> Result<()> {
    let status = match (state.exit_code, state.exit_signal) {
        (Some(code), _) => format!("exit {code}"),
        (_, Some(sig)) => format!("signal {sig}"),
        _ => "exited".into(),
    };
    tty.output(format!("\r\n[Terminal {status}]\r\n").as_bytes())
        .await
}
