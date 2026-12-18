//! Bounded, typed requests for a single terminal and its replay position.
use super::{TIMEOUT, TerminalCommand};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use lil_code_client::Client;
use lil_code_protocol::methods::{
    Method, TERMINAL_INPUT, TERMINAL_OPEN, TERMINAL_READ, TERMINAL_RESIZE,
};
use lil_code_protocol::{
    OpenTerminal, ReadTerminal, ResizeTerminal, Terminal, TerminalInput, TerminalOutput,
};
use serde::{Serialize, de::DeserializeOwned};
use zeroize::{Zeroize, Zeroizing};

const READ_LIMIT: u32 = 65536;
const MAX_RESPONSE: usize = 128 * 1024;

pub(super) struct Session {
    client: Client,
    pub(super) id: String,
    pub(super) cursor: u64,
}

pub(super) struct Frame {
    pub(super) terminal: Terminal,
    pub(super) bytes: Zeroizing<Vec<u8>>,
    pub(super) truncated: bool,
}

fn request_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

// HTTP error bodies must never be rendered on a raw terminal.
async fn call<I: Serialize, O: DeserializeOwned>(
    client: &Client,
    method: Method<I, O>,
    params: &I,
) -> Result<O> {
    let name = method.name();
    client
        .request(method, params)
        .await
        .map_err(|error| match error {
            lil_code_client::Error::Rejected { status, .. }
            | lil_code_client::Error::InvalidResponse(status) => {
                anyhow::anyhow!("{name} failed (HTTP {status})")
            }
            _ => anyhow::anyhow!("Could not complete {name}"),
        })
}

impl Session {
    pub(super) async fn connect(
        client: Client,
        command: TerminalCommand,
        (columns, rows): (u16, u16),
    ) -> Result<Self> {
        let client = client.with_limits(TIMEOUT, MAX_RESPONSE);
        let (id, cursor) = match command {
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
                let opened = call(
                    &client,
                    TERMINAL_OPEN,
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
        ensure!(client.is_displayable_id(&id), "Invalid terminal identifier");
        Ok(Self { client, id, cursor })
    }

    pub(super) async fn read(&mut self) -> Result<Frame> {
        let output = call(
            &self.client,
            TERMINAL_READ,
            &ReadTerminal {
                terminal_id: self.id.clone(),
                cursor: self.cursor,
                limit: Some(READ_LIMIT),
            },
        )
        .await?;
        let next = output.next_cursor;
        let frame = Frame::decode(output, &self.id, self.cursor)?;
        self.cursor = next;
        Ok(frame)
    }

    pub(super) async fn resize(&self, (columns, rows): (u16, u16)) -> Result<()> {
        let ack = call(
            &self.client,
            TERMINAL_RESIZE,
            &ResizeTerminal {
                request_id: request_id(),
                terminal_id: self.id.clone(),
                columns,
                rows,
            },
        )
        .await?;
        ensure!(ack.ok, "Terminal resize rejected");
        Ok(())
    }

    pub(super) async fn input(&self, bytes: &mut [u8]) -> Result<()> {
        let input = PendingInput(TerminalInput {
            request_id: request_id(),
            terminal_id: self.id.clone(),
            data_base64: STANDARD.encode(&*bytes),
        });
        bytes.zeroize();
        let ack = call(&self.client, TERMINAL_INPUT, &input.0).await?;
        ensure!(ack.ok, "Terminal input rejected");
        Ok(())
    }
}

// A signal may cancel the HTTP request before the response arrives.
struct PendingInput(TerminalInput);

impl Drop for PendingInput {
    fn drop(&mut self) {
        self.0.data_base64.zeroize();
    }
}

impl Frame {
    fn decode(frame: TerminalOutput, id: &str, cursor: u64) -> Result<Self> {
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
                && frame.start_cursor.checked_add(bytes.len() as u64) == Some(frame.next_cursor)
                && frame.next_cursor <= state.cursor
                && (frame.next_cursor == state.cursor || !bytes.is_empty()),
            "Invalid terminal replay cursor"
        );
        Ok(Self {
            terminal: frame.terminal,
            truncated: frame.truncated,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_checks_identity_and_progress_before_display() -> Result<()> {
        let mut output = TerminalOutput {
            terminal: Terminal {
                terminal_id: "t".into(),
                project_id: "p".into(),
                thread_id: None,
                columns: 80,
                rows: 24,
                running: true,
                exit_code: None,
                exit_signal: None,
                first_cursor: 10,
                cursor: 15,
            },
            start_cursor: 10,
            next_cursor: 12,
            truncated: true,
            data_base64: STANDARD.encode([0, 255]),
        };
        let frame = Frame::decode(output.clone(), "t", 0)?;
        assert!(frame.truncated);
        assert_eq!(frame.bytes.as_slice(), &[0, 255]);
        assert!(Frame::decode(output.clone(), "other", 0).is_err());
        assert!(Frame::decode(output.clone(), "t", 10).is_err());

        output.next_cursor = 10;
        assert!(Frame::decode(output.clone(), "t", 0).is_err());
        output.data_base64.clear();
        assert!(Frame::decode(output.clone(), "t", 0).is_err());
        output.terminal.cursor = 10;
        assert!(Frame::decode(output, "t", 0)?.bytes.is_empty());
        Ok(())
    }
}
