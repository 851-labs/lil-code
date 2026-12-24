//! Small pieces that several features draw the same way.

use crate::App;
use lil_rune_core::{Failure, Recovery, model::Open, protocol::Status};
use rune::{Color, El, Icon, Tx, col, row, text};
use rune_kit::{
    Button, ButtonVariant, Callout, ControlSize, IconButton, IconButtonVariant, Kit, Spinner,
};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Spell out characters that would otherwise hide, reorder or pad text.
/// Use it for anything a repository, agent or other computer wrote that a
/// person reads before deciding something.
pub fn visible(words: &str) -> String {
    let mut out = String::with_capacity(words.len());
    let mut last = ' ';
    let mut rest = words.chars().peekable();
    while let Some(c) = rest.next() {
        let hidden = match c {
            '\n' | '\t' => false,
            // Half of a line ending. Alone it can overwrite a line.
            '\r' => rest.peek() != Some(&'\n'),
            // An ordinary part of many emoji, but nothing after plain text.
            '\u{FE0F}' => last.is_ascii() && !last.is_ascii_digit(),
            '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0E}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E0FFF}' => true,
            _ => c.is_control(),
        };
        if hidden {
            out.push_str(&format!("\\u{{{:X}}}", c as u32));
        } else {
            out.push(c);
        }
        last = c;
    }
    out
}

/// A centered message for a view with nothing in it.
pub fn empty(k: &Kit, title: &str, detail: &str) -> El {
    col()
        .key("empty")
        .w_full()
        .h_full()
        .center()
        .gap(6.0)
        .padding(24.0)
        .child(
            text(title.to_owned())
                .font(k.ty.body_medium)
                .color(k.c.text_base),
        )
        .child(
            text(detail.to_owned())
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .max_w(360.0)
                .wrap()
                .align(rune::Align::Center),
        )
}

pub fn loading(k: &Kit, label: &str) -> El {
    row()
        .key("loading")
        .w_full()
        .center()
        .gap(8.0)
        .padding(24.0)
        .role("status")
        .label(label.to_owned())
        .child(Spinner::new().build(k))
        .child(text(label.to_owned()).font(k.ty.ui).color(k.c.text_muted))
}

/// A page heading with an optional explanation.
pub fn heading(k: &Kit, title: &str, detail: &str) -> El {
    let mut head = col().key(named("heading", title)).w_full().gap(4.0).child(
        text(title.to_owned())
            .font(k.ty.body_medium)
            .color(k.c.text_base),
    );
    if !detail.is_empty() {
        head = head.child(note(k, detail));
    }
    head
}

/// A name for something that comes and goes among siblings, so what follows
/// it keeps its own state.
fn named(kind: &str, words: &str) -> String {
    let mut hash = DefaultHasher::new();
    words.hash(&mut hash);
    format!("{kind}-{:x}", hash.finish())
}

/// Secondary text that wraps.
pub fn note(k: &Kit, words: &str) -> El {
    text(words.to_owned())
        .key(named("note", words))
        .font(k.ty.ui)
        .color(k.c.text_muted)
        .w_full()
        .wrap()
}

/// A labelled control in a settings form.
pub fn field(k: &Kit, label: &str, control: El) -> El {
    col()
        .key(named("field", label))
        .w_full()
        .gap(6.0)
        .child(
            text(label.to_owned())
                .font(k.ty.ui_medium)
                .color(k.c.text_base),
        )
        .child(control)
}

/// A bordered group of related content.
pub fn card(k: &Kit) -> El {
    col()
        .w_full()
        .padding(16.0)
        .gap(12.0)
        .radius(k.radius.md)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
}

pub fn button(
    k: &Kit,
    key: &str,
    label: &str,
    variant: ButtonVariant,
    enabled: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    Button::new(label.to_owned())
        .variant(variant)
        .control_size(ControlSize::Regular)
        .disabled(!enabled)
        .on_press(press)
        .build(k)
        .key(key.to_owned())
}

pub fn icon_button(
    k: &Kit,
    key: &str,
    icon: &'static Icon,
    label: &str,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    IconButton::new(icon)
        .variant(IconButtonVariant::GhostMuted)
        .label(label.to_owned())
        .on_press(press)
        .build(k)
        .key(key.to_owned())
}

/// What went wrong and what to do next.
pub fn failure(k: &Kit, failure: &Failure) -> El {
    let (title, next) = match failure.recovery() {
        Recovery::Edit => ("Check this and try again", ""),
        Recovery::Refresh => (
            "Something changed",
            "Review the latest state, then try again.",
        ),
        Recovery::Access => ("Not permitted", "This connection doesn’t have that access."),
        Recovery::Rediscover => (
            "This server is different",
            "The app and server don’t agree about this action. Update whichever is older.",
        ),
        Recovery::Confirm => (
            "Not confirmed",
            "It may have worked. Check the current state before retrying.",
        ),
        Recovery::Inspect => (
            "Needs a check",
            "It may be partly done. Look at the result before doing anything else.",
        ),
        Recovery::Reconnect => ("Can’t reach the server", ""),
    };
    let mut words = failure.to_string();
    if !words.ends_with(['.', '?', '!', '…']) {
        words.push('.');
    }
    if !next.is_empty() {
        words = format!("{words} {next}");
    }
    Callout::danger()
        .title(title)
        .description(words)
        .build(k)
        .role("alert")
        .key("failure")
}

/// A status in words and color. Unknown ones keep the server's own name.
pub fn status(k: &Kit, status: &Open<Status>) -> (String, Color) {
    let c = &k.c;
    match status {
        Open::Unknown(name) => (format!("Unknown ({name})"), c.text_muted),
        Open::Known(status) => match status {
            Status::Running => ("Running".into(), c.text_accent),
            Status::Waiting => ("Waiting for you".into(), c.text_accent),
            Status::Stopping => ("Stopping".into(), c.text_muted),
            Status::Completed => ("Done".into(), c.text_muted),
            Status::Failed => ("Failed".into(), c.text_base),
            Status::Cancelled => ("Canceled".into(), c.text_faint),
            Status::Interrupted => ("Interrupted".into(), c.text_base),
        },
    }
}

/// How long ago, briefly.
pub fn ago(then_ms: u64, now_ms: u64) -> String {
    let seconds = now_ms.saturating_sub(then_ms) / 1000;
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86_400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86_400),
    }
}
