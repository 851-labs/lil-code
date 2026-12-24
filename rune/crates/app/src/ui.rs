//! Small pieces that several features draw the same way.

use crate::App;
use lil_rune_core::{Failure, Recovery, model::Open, protocol::Status};
use rune::{Color, El, Icon, Tx, col, row, text};
use rune_kit::headless::{FieldGroup, TextField};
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
            // These join letters in some scripts and people in some emoji.
            '\u{200C}' | '\u{200D}' => {
                let joins = |c: char| !c.is_ascii() && !('\u{200C}'..='\u{200D}').contains(&c);
                !joins(last) || !rest.peek().is_some_and(|c| joins(*c))
            }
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

/// Exact words for a scrolling block. As well as [`visible`], it says where
/// a long blank stretch would push the rest out of view.
pub fn exact(words: &str) -> String {
    let words = visible(words);
    let blank = |c: char| c.is_whitespace() || c == '\u{2800}';
    let mut out = String::with_capacity(words.len());
    let mut rest = words.as_str();
    while !rest.is_empty() {
        let at = rest.find(blank).unwrap_or(rest.len());
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let gap = &rest[..rest.find(|c| !blank(c)).unwrap_or(rest.len())];
        rest = &rest[gap.len()..];
        let lines = gap.matches('\n').count();
        let (before, last) = gap.rsplit_once('\n').unwrap_or(("", gap));
        if lines > 4 || before.chars().count() > 160 {
            out.push_str(&match lines {
                0..=2 => "\n⟨blank line⟩\n".into(),
                _ => format!("\n⟨{} blank lines⟩\n", lines - 1),
            });
        } else if lines > 0 {
            out.push_str(before);
            out.push('\n');
        }
        match last.chars().count() {
            wide @ 41.. => out.push_str(&format!("⟨{wide} spaces⟩")),
            _ => out.push_str(last),
        }
    }
    out
}

/// Whether a short block can't show all of these words at once.
pub fn scrolls(words: &str) -> bool {
    let lines = words.lines().map(|line| 1 + line.chars().count() / 60);
    lines.take(12).sum::<usize>() > 11
}

/// Says that a block goes on below what it shows.
pub fn more(k: &Kit) -> El {
    text("This is long. Scroll to read all of it.")
        .key("more-below")
        .font(k.ty.small)
        .color(k.c.warning.fg)
        .role("note")
        .w_full()
        .wrap()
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
            .color(k.c.text_base)
            .role("heading"),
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
        .wrap_anywhere()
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
        // Focus stays on a button that turns off while it works. Hard-disabling
        // it would hand focus, and the next press, to some other action.
        .aria_disabled(!enabled)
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

/// A callout that a screen reader reads out whole when it appears. By itself
/// one says only its title.
pub trait Says {
    fn says(self, title: impl Into<String>, words: impl Into<String>) -> Self;
}

impl Says for Callout {
    fn says(self, title: impl Into<String>, words: impl Into<String>) -> Self {
        let (title, words) = (title.into(), words.into());
        let end = if title.ends_with(['.', '?', '!', '…']) {
            ""
        } else {
            "."
        };
        self.label(format!("{title}{end} {words}"))
            .title(title)
            .description(words)
    }
}

/// What went wrong and what to do next.
pub fn failure(k: &Kit, failure: &Failure) -> El {
    // The server's words for these name its own methods, or leave out where.
    let known = match failure.code() {
        Some("resume_unavailable") => Some((
            "The agent can’t continue",
            "It has no session to go on from. Choose Retry on the last turn, or start a new conversation.",
        )),
        Some("queue_full") => Some((
            "The queue is full",
            "A conversation can queue 32 prompts, 1 MB in all. Remove one, or wait for one to run.",
        )),
        Some("terminal_limit") => Some((
            "No room for another terminal",
            "The server has 16 open, counting every project. Close one, here or in another project, then try again.",
        )),
        Some("checkout_unavailable") => Some((
            "The folder isn’t available",
            "It was moved, replaced or removed. If it’s the project’s folder, check it in Settings. If it was a worktree, start a new conversation.",
        )),
        _ if failure.revoked() => Some((
            "Access ended",
            "The server stopped accepting this app’s access here. That happens when a project’s folder or trust changes, or when access is revoked.",
        )),
        _ => None,
    };
    if let Some((title, words)) = known {
        return Callout::danger()
            .wrap_anywhere()
            .says(title, words)
            .build(k)
            .role("alert")
            .key("failure");
    }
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
        Recovery::Confirm => ("Not confirmed", "Check the current state before retrying."),
        Recovery::Inspect => (
            "Needs a check",
            "It may be partly done. Look at the result before doing anything else.",
        ),
        Recovery::Reconnect => ("Can’t reach the server", ""),
    };
    let mut words = visible(&failure.to_string());
    if !words.ends_with(['.', '?', '!', '…']) {
        words.push('.');
    }
    if !next.is_empty() {
        words = format!("{words} {next}");
    }
    Callout::danger()
        .wrap_anywhere()
        .says(title, words)
        .build(k)
        .role("alert")
        .key("failure")
}

/// Tie a problem to the field it's about, so it's read again there. Only the
/// app's own checks are about one field.
pub fn explained(control: El, failure: Option<&Failure>) -> El {
    match failure {
        Some(Failure::Invalid(words)) => control.append_control_description(words),
        _ => control,
    }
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
            Status::Cancelled => ("Canceled".into(), c.text_muted),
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

/// A labelled control with a hint, or what's wrong in its place. Rune's own
/// `Field` sets those lines too tight to wrap.
#[derive(Default)]
pub struct Field {
    label: String,
    hint: String,
    error: Option<String>,
    control: Option<El>,
}

impl Field {
    pub fn new(label: &str, control: El) -> Self {
        Self {
            label: label.into(),
            control: Some(control),
            ..Self::default()
        }
    }

    pub fn hint(mut self, words: &str) -> Self {
        self.hint = words.into();
        self
    }

    pub fn error(mut self, words: Option<&str>) -> Self {
        self.error = words.map(Into::into);
        self
    }

    pub fn build(self, k: &Kit) -> El {
        let error = self.error.filter(|words| !words.trim().is_empty());
        let hint = Some(self.hint).filter(|words| error.is_none() && !words.is_empty());
        let mut control = self.control;
        // On the control itself, where it's read along with the name.
        if let Some(words) = error.as_ref().or(hint.as_ref()) {
            control = control.map(|el| el.append_control_description(words));
        }
        FieldGroup::new(col().w_full().gap(6.0).items_start())
            .label(self.label.clone())
            .build()
            .child(
                text(self.label)
                    .key("label")
                    .font(k.ty.ui_medium)
                    .color(k.c.text_base)
                    .a11y_hidden(),
            )
            .children(control)
            .children(hint.map(|words| {
                text(words)
                    .key("hint")
                    .w_full()
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .wrap()
                    .a11y_hidden()
            }))
            .children(error.map(|words| {
                TextField::error_live_region(
                    text(words)
                        .key("error")
                        .w_full()
                        .font(k.ty.small_medium)
                        .color(k.c.danger.fg)
                        .wrap(),
                )
            }))
    }
}

/// Give this focus once it's there, and scroll the page to it.
pub fn land(tx: &mut Tx, key: impl Into<String>, ring: bool) {
    let key = key.into();
    tx.focus_when_shown(key.clone(), ring);
    tx.scroll_into_view(key);
}

/// Give a field of many lines its key. It scrolls by itself, so the page has to
/// be told to show it when focus arrives.
pub fn area(field: El, key: impl Into<String>) -> El {
    let key = key.into();
    field
        .key(key.clone())
        .on_focus_within_change(move |_: &mut App, within, tx: &mut Tx| {
            if within {
                tx.scroll_into_view(key.clone());
            }
        })
}

/// The edge of a field, easy to see on any page without shouting.
pub fn edge(k: &Kit) -> Color {
    let quiet = if k.dark { 0.5 } else { 0.12 };
    k.c.text_muted.mix(k.c.bg_base, quiet)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_gaps_say_how_long_they_are() {
        let plain = "a  b\n\n    c\n";
        assert_eq!(exact(plain), plain);
        let lines = format!("a{}b", "\n".repeat(201));
        assert_eq!(exact(&lines), "a\n⟨200 blank lines⟩\nb");
        for blank in [' ', '\u{a0}', '\u{2800}'] {
            let wide = format!("run{}| sh", blank.to_string().repeat(6000));
            assert_eq!(exact(&wide), "run⟨6000 spaces⟩| sh");
        }
        let padded = format!("a\n{}\n:b", "\u{a0}".repeat(6000));
        assert_eq!(exact(&padded), "a\n⟨blank line⟩\n:b");
        assert!(scrolls(&"x\n".repeat(12)) && scrolls(&"x".repeat(900)));
        assert!(!scrolls("npm run build"));
    }
}
