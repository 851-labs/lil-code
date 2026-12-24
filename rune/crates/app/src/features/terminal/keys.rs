//! What a key, a click or a paste sends to the program, as xterm does.

use alacritty_terminal::{index::Point, term::TermMode};
use rune::{Key, KeyEvent, Mods};

/// The bytes for a key, or `None` when the key means nothing to a terminal.
/// `base` is the character the key types with no modifiers held.
pub fn encode(
    event: &KeyEvent,
    base: Option<char>,
    mode: TermMode,
    option_is_meta: bool,
) -> Option<Vec<u8>> {
    let mods = event.mods;
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let escaped = |bytes: &[u8]| {
        let mut out = Vec::with_capacity(bytes.len() + 1);
        if mods.alt {
            out.push(0x1b);
        }
        out.extend_from_slice(bytes);
        out
    };
    Some(match &event.key {
        Key::Enter => escaped(b"\r"),
        Key::Backspace if mods.ctrl => escaped(b"\x08"),
        Key::Backspace => escaped(b"\x7f"),
        Key::Tab if mods.shift => b"\x1b[Z".to_vec(),
        Key::Tab => escaped(b"\t"),
        Key::Escape => escaped(b"\x1b"),
        // Every shell's line editor moves by word on these, unlike `CSI 1;3D`.
        Key::Left if alt_alone(mods) => b"\x1bb".to_vec(),
        Key::Right if alt_alone(mods) => b"\x1bf".to_vec(),
        Key::Up => arrow('A', mods, app_cursor),
        Key::Down => arrow('B', mods, app_cursor),
        Key::Right => arrow('C', mods, app_cursor),
        Key::Left => arrow('D', mods, app_cursor),
        Key::Home => arrow('H', mods, app_cursor),
        Key::End => arrow('F', mods, app_cursor),
        Key::Insert => tilde(2, mods),
        Key::Delete => tilde(3, mods),
        Key::PageUp => tilde(5, mods),
        Key::PageDown => tilde(6, mods),
        Key::Function(number) => function(*number, mods)?,
        Key::Text(text) => typed(text, base, mods, option_is_meta)?,
        // Off macOS a Control chord arrives as a command.
        Key::Command(letter) if mods.ctrl => {
            escaped(&[control(base.filter(char::is_ascii).unwrap_or(*letter))?])
        }
        _ => return None,
    })
}

fn alt_alone(mods: Mods) -> bool {
    mods.alt && !mods.ctrl && !mods.shift
}

/// xterm's modifier number, when any are held.
fn modifier(mods: Mods) -> Option<u8> {
    let bits = u8::from(mods.shift) | u8::from(mods.alt) << 1 | u8::from(mods.ctrl) << 2;
    (bits != 0).then_some(bits + 1)
}

fn arrow(letter: char, mods: Mods, app_cursor: bool) -> Vec<u8> {
    match modifier(mods) {
        Some(number) => format!("\x1b[1;{number}{letter}"),
        None if app_cursor => format!("\x1bO{letter}"),
        None => format!("\x1b[{letter}"),
    }
    .into_bytes()
}

fn tilde(code: u8, mods: Mods) -> Vec<u8> {
    match modifier(mods) {
        Some(number) => format!("\x1b[{code};{number}~"),
        None => format!("\x1b[{code}~"),
    }
    .into_bytes()
}

fn function(number: u8, mods: Mods) -> Option<Vec<u8>> {
    if let 1..=4 = number {
        let letter = char::from(b'P' + number - 1);
        return Some(
            match modifier(mods) {
                Some(held) => format!("\x1b[1;{held}{letter}"),
                None => format!("\x1bO{letter}"),
            }
            .into_bytes(),
        );
    }
    // The numbering skips where the VT220 had other keys.
    const CODES: [u8; 16] = [
        15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
    ];
    let code = CODES.get(usize::from(number.checked_sub(5)?))?;
    Some(tilde(*code, mods))
}

fn typed(text: &str, base: Option<char>, mods: Mods, option_is_meta: bool) -> Option<Vec<u8>> {
    if text.is_empty() {
        return None;
    }
    if mods.ctrl {
        let mut chars = text.chars();
        let only = chars.next().filter(|_| chars.next().is_none())?;
        // The layout may already have applied Control.
        let byte = if only.is_control() {
            only as u8
        } else {
            control(only).or_else(|| control(base?))?
        };
        return Some(if mods.alt {
            vec![0x1b, byte]
        } else {
            vec![byte]
        });
    }
    if mods.alt && option_is_meta {
        let mut plain = base.map_or_else(|| text.to_owned(), String::from);
        if mods.shift {
            plain = plain.to_uppercase();
        }
        return Some(format!("\x1b{plain}").into_bytes());
    }
    Some(text.as_bytes().to_vec())
}

fn control(letter: char) -> Option<u8> {
    Some(match letter {
        'a'..='z' | 'A'..='Z' => letter as u8 & 0x1f,
        ' ' | '@' | '2' => 0,
        '[' | '{' | '3' => 0x1b,
        '\\' | '|' | '4' => 0x1c,
        ']' | '}' | '5' => 0x1d,
        '^' | '~' | '6' => 0x1e,
        '_' | '/' | '-' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

// Pointer

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Down,
    Drag,
    Up,
}

/// Report a mouse button, or a wheel step as buttons 64 and 65.
pub fn mouse(button: u8, press: Press, at: Point, mods: Mods, mode: TermMode) -> Option<Vec<u8>> {
    if at.line.0 < 0 {
        return None;
    }
    let held = u8::from(mods.shift) << 2 | u8::from(mods.alt) << 3 | u8::from(mods.ctrl) << 4;
    let motion = if press == Press::Drag { 32 } else { 0 };
    let (column, line) = (at.column.0 + 1, at.line.0 as usize + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if press == Press::Up { 'm' } else { 'M' };
        let code = button + held + motion;
        return Some(format!("\x1b[<{code};{column};{line}{end}").into_bytes());
    }
    // The old form holds one byte per number and can't say which was released.
    let button = if press == Press::Up { 3 } else { button };
    let byte = |number: usize| u8::try_from(number + 32).ok();
    Some(vec![
        0x1b,
        b'[',
        b'M',
        32 + button + held + motion,
        byte(column)?,
        byte(line)?,
    ])
}

// Paste

/// Pasted text as the program will get it. Control characters go, so a paste
/// can't press keys or end bracketed paste early.
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    let mut clean = String::with_capacity(text.len());
    let mut last = ' ';
    for letter in text.chars() {
        match letter {
            '\n' if last == '\r' => {}
            '\n' | '\r' => clean.push('\r'),
            '\t' => clean.push('\t'),
            _ if letter.is_control() => {}
            _ => clean.push(letter),
        }
        last = letter;
    }
    if mode.contains(TermMode::BRACKETED_PASTE) {
        clean.insert_str(0, "\x1b[200~");
        clean.push_str("\x1b[201~");
    }
    clean.into_bytes()
}

/// How many lines a paste would run right away.
pub fn runs(text: &str, mode: TermMode) -> usize {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        return 0;
    }
    // Old line ends press Return too, as in `paste`.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.lines().count() * usize::from(text.contains('\n'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_line_end_counts_as_a_line() {
        for words in ["a\rb\rc", "a\nb\nc", "a\r\nb\r\nc"] {
            assert_eq!(paste(words, TermMode::empty()), b"a\rb\rc");
            assert_eq!(runs(words, TermMode::empty()), 3);
        }
        assert_eq!(runs("a", TermMode::empty()), 0);
        assert_eq!(runs("a\rb", TermMode::BRACKETED_PASTE), 0);
    }
}
