//! ACP titles, arguments and native IDs can contain private data. Only the
//! category, state and filtered text output reach clients, under a fresh host ID.
use crate::{Event, Runtime, uid};
use anyhow::{Result, ensure};
use miso_protocol::{EntryContent, ToolCall, ToolState};
use std::collections::BTreeMap;

struct ActiveTool {
    id: String,
    call: ToolCall,
    output: String,
}

#[derive(Default)]
pub(crate) struct Tools {
    active: BTreeMap<String, ActiveTool>,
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
        self.end(sink, native_id, ToolState::Interrupted, None)?;
        let id = uid();
        self.active.insert(
            native_id.to_owned(),
            ActiveTool {
                id: id.clone(),
                call: call.clone(),
                output: String::new(),
            },
        );
        sink.emit(Event::Entry(
            id,
            EntryContent::Tool {
                call,
                state: ToolState::Running,
                output: None,
            },
        ))
    }

    /// ACP sends the whole content each time, so it replaces the last one.
    pub(crate) fn receive(&mut self, native_id: &str, text: String) {
        if let Some(tool) = self.active.get_mut(native_id) {
            tool.output = text;
        }
    }

    /// Take the text last received. Check it again before passing it to end.
    pub(crate) fn output(&mut self, native_id: &str) -> Option<String> {
        self.active
            .get_mut(native_id)
            .map(|tool| std::mem::take(&mut tool.output))
            .filter(|text| !text.is_empty())
    }

    pub(crate) fn end(
        &mut self,
        sink: &mut dyn Runtime,
        native_id: &str,
        state: ToolState,
        output: Option<String>,
    ) -> Result<()> {
        if let Some(ActiveTool { id, call, .. }) = self.active.remove(native_id) {
            sink.emit(Event::Entry(
                id,
                EntryContent::Tool {
                    call,
                    state,
                    output,
                },
            ))?;
        }
        Ok(())
    }
}
