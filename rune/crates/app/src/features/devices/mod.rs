//! Paired devices and importing earlier sessions.

mod import;
mod pairing;
#[cfg(test)]
mod tests;

use crate::{App, Hint, Route, Section};
use lil_rune_core::Prepared;
use rune::{Cx, El};
use rune_kit::Kit;
use serde_json::Value;

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "device.invite",
    "device.join",
    "device.list",
    "device.revoke",
    "session.preview",
    "session.import",
];

#[derive(Default)]
pub struct State {
    pairing: pairing::State,
    import: import::State,
}

impl State {
    pub fn settled(&mut self) {
        self.pairing.settled();
        super::clear(&mut self.import.failure);
    }

    /// Drop everything loaded from a server. An invitation keeps working, so
    /// it stays in sight.
    pub fn forget(&mut self) {
        self.pairing.forget();
        self.import.forget();
    }

    /// Drop what lets another device in.
    pub fn hide(&mut self) {
        self.pairing.stop();
        self.pairing = pairing::State::default();
    }

    /// Drop what was typed for the last server too.
    pub fn leave(&mut self) {
        self.hide();
        self.import = import::State::default();
    }
}

fn shows(app: &App, section: Section) -> bool {
    app.route == Route::Settings(section)
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    // Membership isn't tied to a project, so project hints can't touch it.
    if shows(app, Section::Devices) && *hint == Hint::Everything {
        pairing::load(app);
    }
}

/// A repeated command got its answer.
pub fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    pairing::resumed(app, item, value);
}

/// A person looked at what became of this.
pub fn checked(app: &mut App, item: &Prepared) {
    pairing::checked(app, item);
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    if shows(app, Section::Devices) {
        pairing::load(app);
        pairing::watch(app);
    } else {
        app.features.devices.pairing.stop();
    }
}

/// Settings › Devices.
pub fn section(app: &App, k: &Kit, _cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    pairing::view(app, k)
}

/// Settings › Import.
pub fn import(app: &App, k: &Kit, _cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    import::view(app, k, layer)
}
