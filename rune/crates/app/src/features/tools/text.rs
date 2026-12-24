//! Text from programs and project files. It's shown exactly, as plain text,
//! with characters that could hide or reorder words made visible.

use crate::{App, ui};
use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{ButtonVariant, Kit};
use serde_json::Value;

/// How much of one block to draw. Copy still takes all of it.
const SHOWN: usize = 32 * 1024;

/// Invisible and direction-changing characters, which can hide instructions.
/// Joiners stay, because emoji and several scripts need them.
fn hidden(c: char) -> bool {
    match c {
        '\n' | '\t' => false,
        '\u{ad}'
        | '\u{61c}'
        | '\u{180e}'
        | '\u{200b}'
        | '\u{200e}'
        | '\u{200f}'
        | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e0fff}' => true,
        c => c.is_control(),
    }
}

/// The same words with nothing hidden.
pub fn reveal(words: &str) -> String {
    let words = words.replace("\r\n", "\n");
    if !words.chars().any(hidden) {
        return words;
    }
    let mut shown = String::with_capacity(words.len());
    for c in words.chars() {
        if hidden(c) {
            shown.push_str(&format!("⟨U+{:04X}⟩", u32::from(c)));
        } else {
            shown.push(c);
        }
    }
    shown
}

/// One line for a name or label, never longer than `limit` characters.
pub fn line(words: &str, limit: usize) -> String {
    let words = reveal(words).replace(['\n', '\t'], " ");
    if words.chars().count() <= limit {
        return words;
    }
    let mut short: String = words.chars().take(limit).collect();
    short.push('…');
    short
}

/// Someone else's words, all of them, even without a space to break at.
pub fn said(k: &Kit, words: &str) -> El {
    ui::note(k, &reveal(words)).wrap_anywhere()
}

/// The same words for a dialog, which only breaks lines between words. A long
/// path or name gets invisible places to break, so all of it stays readable.
pub fn breakable(words: &str) -> String {
    let mut shown = String::with_capacity(words.len());
    let mut run = 0;
    for c in reveal(words).chars() {
        run = if c.is_whitespace() { 0 } else { run + 1 };
        shown.push(c);
        if run > 0 && run % 12 == 0 {
            shown.push('\u{200b}');
        }
    }
    shown
}

/// An element key from a path. Slashes separate keys, so they can't be in one.
pub fn key(prefix: &str, path: &str) -> String {
    format!("{prefix}{}", path.replace('/', "›"))
}

pub fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

/// Untrusted text in a bounded, scrolling block.
pub fn block(k: &Kit, key: &str, label: &str, words: &str) -> El {
    let mut end = words.len().min(SHOWN);
    while !words.is_char_boundary(end) {
        end -= 1;
    }
    let body = text(reveal(&words[..end]))
        .font(k.ty.mono)
        .color(k.c.text_base)
        .w_full()
        .wrap_anywhere()
        .selectable(true);
    let area = col()
        .key(key.to_owned())
        .w_full()
        .max_h(260.0)
        .padding(12.0)
        .radius(k.radius.sm)
        .fill(k.c.bg_deep)
        .border(1.0, k.c.border_weak)
        .role("region")
        .label(label.to_owned())
        .child(body)
        .scroll(ScrollSpec::default());
    if end == words.len() {
        return area;
    }
    let all = words.to_owned();
    col().w_full().gap(6.0).child(area).child(
        row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(
                text(format!(
                    "Showing the first {} KB of {} KB.",
                    end / 1024,
                    words.len() / 1024
                ))
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .grow(1.0),
            )
            .child(ui::button(
                k,
                &format!("{key}-copy"),
                "Copy all",
                ButtonVariant::Ghost,
                true,
                move |_: &mut App, tx| tx.copy(all.clone()),
            )),
    )
}

/// A name and its value on one row of a review.
pub fn fact(k: &Kit, name: &str, value: &str, mono: bool) -> El {
    row()
        .key(key("fact-", name))
        .w_full()
        .items_start()
        .gap(12.0)
        .child(
            text(name.to_owned())
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .w(112.0),
        )
        .child(
            text(reveal(value))
                .font(if mono { k.ty.mono } else { k.ty.ui })
                .color(k.c.text_base)
                .wrap_anywhere()
                .selectable(true)
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_and_reordering_characters_become_visible() {
        assert_eq!(reveal("safe\u{202e}txt"), "safe⟨U+202E⟩txt");
        assert_eq!(
            reveal("a\u{200b}b\u{e0041}\u{1b}[2J"),
            "a⟨U+200B⟩b⟨U+E0041⟩⟨U+001B⟩[2J"
        );
        let plain = "naïve 日本語 👩‍💻\n\tnext";
        assert_eq!(reveal(plain), plain);
        assert_eq!(line("one\ntwo three", 7), "one two…");
    }
}
