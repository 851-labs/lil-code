//! Native call IDs may contain private provider data. Only fresh local IDs,
//! tool categories and coalesced progress states enter the activity log.

use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use lil_code_protocol::{InteractionEvent, ToolKind, ToolOutcome, ToolProgress};

use crate::{Event, Runtime, uid};

struct ActiveTool {
    id: String,
    progress: Option<ToolProgress>,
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
        tool: ToolKind,
    ) -> Result<()> {
        ensure!(
            !native_id.trim().is_empty() && native_id.len() <= 512 && !native_id.contains('\0'),
            "Invalid tool ID"
        );
        self.end(sink, native_id, ToolOutcome::Interrupted)?;
        let tool_id = uid();
        self.active.insert(
            native_id.to_owned(),
            ActiveTool {
                id: tool_id.clone(),
                progress: None,
            },
        );
        sink.emit(Event::Activity(InteractionEvent::ToolStarted {
            tool_id,
            tool,
        }))
    }

    pub(crate) fn update(
        &mut self,
        sink: &mut dyn Runtime,
        native_id: &str,
        progress: ToolProgress,
    ) -> Result<()> {
        if let Some(tool) = self.active.get_mut(native_id)
            && tool.progress != Some(progress)
        {
            tool.progress = Some(progress);
            sink.emit(Event::Activity(InteractionEvent::ToolUpdated {
                tool_id: tool.id.clone(),
                progress,
            }))?;
        }
        Ok(())
    }

    pub(crate) fn end(
        &mut self,
        sink: &mut dyn Runtime,
        native_id: &str,
        outcome: ToolOutcome,
    ) -> Result<()> {
        if let Some(tool) = self.active.remove(native_id) {
            sink.emit(Event::Activity(InteractionEvent::ToolEnded {
                tool_id: tool.id,
                outcome,
            }))?;
        }
        Ok(())
    }
}
