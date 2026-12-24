//! Not built yet.

use crate::{App, Hint};
use rune::{Cx, El, col};
use rune_kit::Kit;

pub const METHODS: &[&str] = &[];

#[derive(Default)]
pub struct State;

impl State {
    pub fn forget(&mut self) {}
}

pub fn refresh(_app: &mut App, _hint: &Hint) {}

pub fn opened(_app: &mut App) {}

pub enum Action {
    NewThread,
    Settings,
    Sidebar,
    Panel,
}

pub fn command(_app: &App, _key: &rune::KeyEvent) -> Option<Action> {
    None
}

pub fn general(_app: &App, _k: &Kit, _cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    col()
}

pub fn section(_app: &App, _k: &Kit, _cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    col()
}
