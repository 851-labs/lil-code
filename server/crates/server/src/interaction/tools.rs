//! Native call IDs may contain private provider data. Only fresh local IDs,
//! tool categories and coalesced progress states enter the activity log.

use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use lil_code_protocol::{InteractionEvent, ToolKind, ToolOutcome, ToolProgress};

use super::valid_text;
use crate::{uid, worker::Sink};

struct ActiveTool {
    id: String,
    progress: Option<ToolProgress>,
}

#[derive(Default)]
pub(crate) struct Tools {
    active: BTreeMap<String, ActiveTool>,
}

impl Tools {
    pub(crate) fn start(&mut self, sink: &Sink, native_id: &str, tool: ToolKind) -> Result<()> {
        ensure!(valid_text(native_id, 512), "Invalid tool ID");
        self.end(sink, native_id, ToolOutcome::Interrupted)?;
        let tool_id = uid();
        self.active.insert(
            native_id.to_owned(),
            ActiveTool {
                id: tool_id.clone(),
                progress: None,
            },
        );
        sink.activity(InteractionEvent::ToolStarted { tool_id, tool })
    }

    pub(crate) fn update(
        &mut self,
        sink: &Sink,
        native_id: &str,
        progress: ToolProgress,
    ) -> Result<()> {
        if let Some(tool) = self.active.get_mut(native_id)
            && tool.progress != Some(progress)
        {
            tool.progress = Some(progress);
            sink.activity(InteractionEvent::ToolUpdated {
                tool_id: tool.id.clone(),
                progress,
            })?;
        }
        Ok(())
    }

    pub(crate) fn end(&mut self, sink: &Sink, native_id: &str, outcome: ToolOutcome) -> Result<()> {
        if let Some(tool) = self.active.remove(native_id) {
            sink.activity(InteractionEvent::ToolEnded {
                tool_id: tool.id,
                outcome,
            })?;
        }
        Ok(())
    }
}
