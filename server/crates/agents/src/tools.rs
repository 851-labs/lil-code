//! ACP titles, results and native IDs can contain private data. Only the
//! category and state reach clients, under a fresh host ID.
use crate::{Event, Runtime, uid};
use anyhow::{Result, ensure};
use miso_protocol::{EntryContent, ToolCall, ToolState};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Tools {
    active: BTreeMap<String, (String, ToolCall)>,
}

impl Tools {
    pub(crate) fn start(
        &mut self,
        sink: &mut dyn Runtime,
        native_id: &str,
        call: ToolCall,
    ) -> Result<()> {
        ensure!(
            !native_id.trim().is_empty() && native_id.len() <= 512 && !native_id.contains('\0'),
            "Invalid tool ID"
        );
        self.end(sink, native_id, ToolState::Interrupted)?;
        let id = uid();
        self.active
            .insert(native_id.to_owned(), (id.clone(), call.clone()));
        sink.emit(Event::Entry(
            id,
            EntryContent::Tool {
                call,
                state: ToolState::Running,
                output: None,
            },
        ))
    }

    pub(crate) fn end(
        &mut self,
        sink: &mut dyn Runtime,
        native_id: &str,
        state: ToolState,
    ) -> Result<()> {
        if let Some((id, call)) = self.active.remove(native_id) {
            sink.emit(Event::Entry(
                id,
                EntryContent::Tool {
                    call,
                    state,
                    output: None,
                },
            ))?;
        }
        Ok(())
    }
}
