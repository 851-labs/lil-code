//! Not built yet.

use crate::{App, Hint};
use rune::{Cx, El, col};
use rune_kit::Kit;

pub const METHODS: &[&str] = &[];

#[derive(Default)]
pub struct State;

impl State {
    pub fn forget(&mut self) {}

    pub fn leave(&mut self) {}
}

pub fn refresh(_app: &mut App, _hint: &Hint) {}

pub fn opened(_app: &mut App) {}

pub fn unsaved(_app: &App) -> Vec<String> {
    vec![]
}

pub fn settled(_app: &mut App, _request_id: &str, _value: &serde_json::Value) {}

pub fn new_thread(_app: &App, _k: &Kit, _cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    col()
}

pub fn view(_app: &App, _k: &Kit, _cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    col()
}
