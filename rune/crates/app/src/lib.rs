//! Lil Code for the desktop, drawn entirely with Rune.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

pub mod app;
mod choices;
#[cfg(test)]
mod conformance;
pub mod features;
#[cfg(test)]
mod keyboard;
pub mod keychain;
#[cfg(test)]
mod recovery;
pub mod shell;
#[cfg(test)]
pub mod testing;
pub mod ui;

pub use app::{App, Hint, Pane, Route, Section};

/// Open the main window.
pub fn run() {
    let chrome = rune::Chrome {
        full_size_content: true,
        traffic_lights: Some((16.0, 25.0)),
        drag_regions: true,
    };
    rune::App::new(shell::spec())
        .chrome(chrome)
        .on_ime(features::terminal::on_ime)
        .on_quit_request(shell::on_quit)
        .run();
}
