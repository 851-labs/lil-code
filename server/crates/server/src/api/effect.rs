//! Work deferred until the command and its receipt have both committed.

use crate::{App, terminal, worker::Job};
use std::sync::Arc;

pub(crate) enum Effect {
    Launch(Box<Job>),
    Cancel(Vec<String>),
    Scheduler(String),
    Terminal(Box<terminal::Effect>),
}

impl Effect {
    pub(crate) fn run(self, app: &Arc<App>) {
        match self {
            Self::Launch(job) => app.launch(*job),
            Self::Terminal(effect) => effect.run(app),
            Self::Scheduler(generation) => app.start_scheduler(generation),
            Self::Cancel(ids) => {
                for id in ids {
                    app.stop(&id)
                }
            }
        }
    }
}
