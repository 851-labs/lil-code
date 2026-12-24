//! Keys, the pointer, the clipboard and input methods.

use super::{
    Menu, State,
    keys::{self, Press},
    session::{self, WAITING},
};
use crate::{App, app::Confirm};
use alacritty_terminal::{
    index::{Point, Side},
    selection::SelectionType,
    term::TermMode,
};
use rune::{Drag, Ime, Key, KeyEvent, Phase, PointerButton, PointerPress, Tx, WheelEvent};
use zeroize::Zeroizing;

/// The button that opens the terminal’s menu.
pub const MENU: &str = "term-menu-button";
/// Everything in the window, for moving focus out of the grid.
pub const WINDOW: &str = "kit-root";

/// More lines than the scrollback holds.
const MOST: i32 = 1_000_000;

/// Copy, paste and select all use Command on a Mac. Elsewhere Control belongs
/// to the shell, so they need Shift too.
fn shortcut(event: &KeyEvent, letter: char) -> bool {
    let mods = event.mods;
    let held = if cfg!(target_os = "macos") {
        mods.cmd && !mods.ctrl && !mods.alt && !mods.shift
    } else {
        mods.ctrl && mods.shift && !mods.alt
    };
    held && event.key == Key::Command(letter)
}

pub fn key(app: &mut App, id: &str, event: &KeyEvent, tx: &mut Tx) -> bool {
    let state = &mut app.features.terminal;
    let option_is_meta = state.option_is_meta || !cfg!(target_os = "macos");
    let fits = state.size;
    let Some(session) = state.sessions.get_mut(id) else {
        return false;
    };
    if shortcut(event, 'c') {
        return copy(app, id, tx);
    }
    if shortcut(event, 'v') {
        paste(id, tx);
        return true;
    }
    if shortcut(event, 'a') {
        session.screen.select_all();
        return true;
    }
    // Every other Command chord is the window's.
    let mods = event.mods;
    if mods.logo || (cfg!(target_os = "macos") && mods.cmd) {
        return false;
    }
    // Tab belongs to the shell, so there has to be another way out. It goes
    // the way Tab would, and from the last control back to the first.
    if event.key == Key::Tab && mods.ctrl {
        if mods.shift {
            tx.focus_previous_in(WINDOW, true);
        } else {
            tx.focus_next_in(WINDOW, true);
        }
        return true;
    }
    let back = !session.screen.alternate() || session.screen.hidden(fits) > 0;
    if mods.shift && !mods.ctrl && !mods.alt && back {
        let rows = session.screen.size().rows;
        let page = i32::from(fits.map_or(rows, |fits| fits.rows.min(rows)));
        let lines = match event.key {
            Key::PageUp => Some(page),
            Key::PageDown => Some(-page),
            Key::Home => Some(MOST),
            Key::End => Some(-MOST),
            _ => None,
        };
        if let Some(lines) = lines {
            session.screen.scroll(lines, fits);
            return true;
        }
    }
    let mode = session.screen.mode();
    let Some(bytes) = keys::encode(event, tx.key_base(), mode, option_is_meta) else {
        return false;
    };
    session.screen.deselect();
    session::send(app, id, &Zeroizing::new(bytes));
    true
}

/// Text an input method composed. It arrives at the window, not the grid.
pub fn on_ime(app: &mut App, event: &Ime, _: &mut Tx) -> bool {
    let state = &mut app.features.terminal;
    let Some(id) = state.selected.clone().filter(|_| state.focused) else {
        return false;
    };
    match event {
        Ime::Preedit(text, ..) => {
            state.composing.clone_from(text);
            // It's drawn at the caret, so bring that into sight as typing does.
            let session = state.sessions.get_mut(&id);
            if let Some(session) = session.filter(|_| !text.is_empty()) {
                session.screen.latest();
            }
        }
        Ime::Commit(text) => {
            state.composing.clear();
            session::send(app, &id, text.as_bytes());
        }
        Ime::Enabled | Ime::Disabled => state.composing.clear(),
        Ime::Select(_) => return false,
    }
    true
}

pub fn focus(app: &mut App, id: &str, focused: bool) {
    let live = app.live;
    let state = &mut app.features.terminal;
    state.focused = focused;
    state.composing.clear();
    let Some(session) = state.sessions.get(id) else {
        return;
    };
    // Nobody typed this, so when it can't arrive it mustn't pause typing.
    if live && session.screen.mode().contains(TermMode::FOCUS_IN_OUT) {
        session::send(app, id, if focused { b"\x1b[I" } else { b"\x1b[O" });
    }
}

// Clipboard

pub fn copy(app: &mut App, id: &str, tx: &mut Tx) -> bool {
    let session = app.features.terminal.sessions.get(id);
    let Some(text) = session.and_then(|session| session.screen.selected()) else {
        return false;
    };
    tx.copy(text);
    true
}

pub fn paste(id: &str, tx: &mut Tx) {
    let id = id.to_owned();
    tx.read_clipboard(move |app: &mut App, content, _| {
        pasted(app, &id, content.text());
    });
}

pub fn pasted(app: &mut App, id: &str, text: &str) {
    let Some(session) = app.features.terminal.sessions.get(id) else {
        return;
    };
    let mode = session.screen.mode();
    if text.is_empty() || session.held.is_some() || !session.shell.running {
        return;
    }
    if text.len() > WAITING {
        app.notify("That’s too much to paste at once. Save it to a file instead.");
        return;
    }
    let bytes = Zeroizing::new(keys::paste(text, mode));
    let lines = keys::runs(text, mode);
    if lines == 0 {
        return session::send(app, id, &bytes);
    }
    let id = id.to_owned();
    app.ask(Confirm {
        title: match lines {
            1 => "Paste a line that ends with Return?".into(),
            lines => format!("Paste {lines} lines?"),
        },
        body: "The program treats each line break as Return, so commands in the text run right away. Paste only text you trust.".into(),
        action: "Paste".into(),
        danger: false,
        run: Box::new(move |app| {
            app.focus = Some(format!("term-screen-{id}"));
            session::send(app, &id, &bytes);
        }),
    });
}

// Pointer

pub fn drag(app: &mut App, id: &str, cell: (f32, f32), event: &Drag, tx: &mut Tx) {
    let fits = app.features.terminal.size;
    let Some(session) = app.features.terminal.sessions.get_mut(id) else {
        return;
    };
    let (point, side) = session.screen.at(event.x, event.y, cell);
    let (mode, mods, button) = (session.screen.mode(), tx.mods(), tx.button());
    // Shift takes the pointer back from the program, as terminals agree.
    if mode.intersects(TermMode::MOUSE_MODE) && !mods.shift && session.shell.running {
        let press = match event.phase {
            Phase::Down => Press::Down,
            Phase::Move => Press::Drag,
            Phase::Up => Press::Up,
        };
        let wanted =
            press != Press::Drag || mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION);
        let code = if button == PointerButton::Middle {
            1
        } else {
            0
        };
        if wanted && let Some(bytes) = keys::mouse(code, press, point, mods, mode) {
            session::send(app, id, &bytes);
        }
        return;
    }
    if button != PointerButton::Primary {
        return;
    }
    match event.phase {
        Phase::Down => {
            let kind = match event.clicks {
                0 | 1 if mods.alt => SelectionType::Block,
                0 | 1 => SelectionType::Simple,
                2 => SelectionType::Semantic,
                _ => SelectionType::Lines,
            };
            if mods.shift && session.screen.term.selection.is_some() {
                session.screen.extend(point, side);
            } else {
                session.screen.select(kind, point, side);
            }
        }
        Phase::Move => {
            // Past an edge, bring more of the scrollback into view.
            let top = f32::from(session.screen.above(fits)) * cell.1;
            let end = fits.map_or(event.h, |fits| top + f32::from(fits.rows) * cell.1);
            if event.y < top {
                session.screen.scroll(1, fits);
            } else if event.y > end.min(event.h) {
                session.screen.scroll(-1, fits);
            }
            let (point, side): (Point, Side) = session.screen.at(event.x, event.y, cell);
            session.screen.extend(point, side);
        }
        Phase::Up => {
            if session.screen.selected().is_none() {
                session.screen.deselect();
            }
        }
    }
}

pub fn wheel(app: &mut App, id: &str, cell: (f32, f32), event: WheelEvent) -> bool {
    let live = app.live;
    let State {
        sessions,
        wheel,
        size: fits,
        ..
    } = &mut app.features.terminal;
    let fits = *fits;
    let Some(session) = sessions.get_mut(id) else {
        return false;
    };
    if event.dy == 0.0 {
        return false;
    }
    if wheel.signum() != event.dy.signum() {
        *wheel = 0.0;
    }
    *wheel += event.dy / cell.1;
    let lines = wheel.trunc().clamp(-200.0, 200.0) as i32;
    *wheel -= wheel.trunc();
    if lines == 0 {
        return true;
    }
    let mode = session.screen.mode();
    let count = lines.unsigned_abs() as usize;
    // Nobody else is there to scroll what a shorter panel hides.
    let live = live && session.shell.running;
    if live && mode.intersects(TermMode::MOUSE_MODE) && !event.mods.shift {
        let (point, _) = session.screen.at(event.x, event.y, cell);
        let code = if lines > 0 { 64 } else { 65 };
        if let Some(step) = keys::mouse(code, Press::Down, point, event.mods, mode) {
            session::send(app, id, &step.repeat(count.min(20)));
        }
    } else if live && session.screen.alternate() {
        if mode.contains(TermMode::ALTERNATE_SCROLL) {
            let letter = if lines > 0 { 'A' } else { 'B' };
            let lead = if mode.contains(TermMode::APP_CURSOR) {
                'O'
            } else {
                '['
            };
            let step = format!("\x1b{lead}{letter}");
            session::send(app, id, step.repeat(count.min(50)).as_bytes());
        }
    } else {
        session.screen.scroll(lines, fits);
    }
    true
}

pub fn menu(app: &mut App, at: PointerPress) {
    app.features.terminal.menu = Some(Menu::At(at));
}
