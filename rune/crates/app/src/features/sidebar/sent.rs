//! Words that were sent stay until it's known whether they took effect. A
//! lost reply is settled on the recovery card, and then the lists tell.

use super::{actions, projects};
use crate::App;

/// What an editor or form sent, while its outcome isn't known.
pub struct Sent {
    /// The request ID.
    pub id: String,
    /// The name or folder in it.
    pub words: String,
    /// What already looked like the result, so it isn't taken for it.
    pub before: Vec<String>,
}

impl Sent {
    /// The recovery card still has it.
    pub fn open(&self, app: &App) -> bool {
        let mut entries = app.unresolved.iter();
        entries.any(|entry| entry.item.request_id == self.id)
    }
}

/// An earlier create may have worked. Another could make a second one.
pub fn unconfirmed(app: &App, method: &str) -> bool {
    app.features.sidebar.settling || app.unresolved.iter().any(|e| e.item.method == method)
}

/// Creating waits for the lists when a lost reply was just settled.
pub fn settling(app: &mut App) {
    let state = &app.features.sidebar;
    if actions::settled(app) || state.projects.settled(app) {
        app.features.sidebar.settling = true;
    }
}

/// The lists are current. Close what took effect and free the rest.
pub fn check(app: &mut App) {
    actions::check(app);
    projects::check(app);
    app.features.sidebar.settling = false;
}
