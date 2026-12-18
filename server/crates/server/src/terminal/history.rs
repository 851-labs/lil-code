//! A fixed ring indexed by absolute byte offset. Never normalize or decode
//! the stream as UTF-8. A PTY can emit arbitrary bytes, including NULs.
use crate::{Error, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use lil_code_protocol::{ReadTerminal, Terminal, TerminalOutput};
use zeroize::Zeroizing;

const HISTORY: usize = 256 * 1024;
const READ_LIMIT: usize = 64 * 1024;

pub(super) struct History {
    pub(super) info: Terminal,
    bytes: Zeroizing<Vec<u8>>,
}

impl History {
    pub(super) fn new(info: Terminal) -> Self {
        Self {
            info,
            bytes: Zeroizing::new(vec![0; HISTORY]),
        }
    }

    pub(super) fn append(&mut self, data: &[u8]) {
        for chunk in data.chunks(HISTORY) {
            let index = (self.info.cursor % HISTORY as u64) as usize;
            let first = chunk.len().min(HISTORY - index);
            self.bytes[index..index + first].copy_from_slice(&chunk[..first]);
            self.bytes[..chunk.len() - first].copy_from_slice(&chunk[first..]);
            self.info.cursor += chunk.len() as u64;
        }
        self.info.first_cursor = self.info.cursor.saturating_sub(HISTORY as u64);
    }

    pub(super) fn read(&self, query: &ReadTerminal) -> Result<TerminalOutput> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_cursors_survive_wraparound_and_binary_input() -> Result<()> {
        let mut history = History::new(Terminal {
            terminal_id: "test".into(),
            project_id: "project".into(),
            thread_id: None,
            columns: 80,
            rows: 24,
            running: true,
            exit_code: None,
            exit_signal: None,
            first_cursor: 0,
            cursor: 0,
        });
        let query = |cursor, limit| ReadTerminal {
            terminal_id: "test".into(),
            cursor,
            limit,
        };
        let data: Vec<u8> = (0..=255).cycle().take(HISTORY + 3).collect();
        history.append(&data);
        let oldest = history.read(&query(0, Some(1)))?;
        assert!(oldest.truncated);
        assert_eq!((oldest.start_cursor, oldest.next_cursor), (3, 4));
        assert_eq!(oldest.data_base64, STANDARD.encode(&data[3..4]));
        let last = history.read(&query(HISTORY as u64 - 1, None))?;
        assert!(!last.truncated);
        assert_eq!(last.data_base64, STANDARD.encode([255, 0, 1, 2]));
        assert_eq!(last.next_cursor, data.len() as u64);
        assert!(
            history
                .read(&query(last.next_cursor, None))?
                .data_base64
                .is_empty()
        );
        assert!(history.read(&query(last.next_cursor + 1, None)).is_err());
        Ok(())
    }
}
