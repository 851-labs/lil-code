//! Small pieces that several features draw the same way.

use crate::App;
use lil_rune_core::{Failure, Recovery, model::Open, protocol::Status};
use rune::{Color, El, Icon, Key, KeyEvent, ScrollSpec, Tx, col, el, row, text};
use rune_kit::headless::{FieldGroup, TextField};
use rune_kit::{
    Button, ButtonSkin, ButtonVariant, Callout, ControlSize, IconButton, IconButtonVariant, Kit,
    ScrollBar, Select, Spinner,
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

/// Whether more than a short block's lines are needed at this many letters each.
fn scrolls(words: &str, wide: usize) -> bool {
    let lines = words.lines().map(|line| 1 + line.chars().count() / wide);
    lines.take(12).sum::<usize>() > 11
}

/// Exact words in a box that scrolls when there are many. The keyboard can
/// scroll it too, since people decide by what it says.
pub fn block(k: &Kit, key: &str, label: &str, words: String, height: f32, fill: Color) -> El {
    let more = scrolls(&words, 60);
    // The box can be narrow, so allow for lines that wrap sooner.
    let stop = scrolls(&words, 24);
    let mut area = col()
        .key(key.to_owned())
        .w_full()
        .max_h(height)
        .padding(12.0)
        .radius(k.radius.sm)
        .fill(fill)
        .border(1.0, k.c.border_weak)
        .role("group")
        .label(label.to_owned())
        .scroll(ScrollSpec::default())
        .child(
            text(words)
                .font(k.ty.mono)
                .color(k.c.text_base)
                .w_full()
                .wrap_anywhere()
                .selectable(true),
        );
    if stop {
        area = area.focusable(true).focus_ring(2.0, -1.0, k.c.border_focus);
    }
    // This wraps the area, so nothing can be added after it.
    let area = area.scroll_bar(k);
    if !more {
        return area;
    }
    col()
        .key(format!("{key}-long"))
        .w_full()
        .gap(6.0)
        .child(area)
        .child(self::more(k))
}

/// A button beside the work, such as on a notice.
pub trait Aside {
    /// Clicking it leaves keyboard focus where it is, so whoever is typing in a
    /// terminal goes on typing there. Tab still reaches it.
    fn aside(self) -> Self;
}

impl Aside for El {
    fn aside(self) -> Self {
        self.keyboard_focus_only().preserve_focus_on_press(true)
    }
}

/// Words that scroll when they don't fit, by keyboard too. `least` and `most`
/// are how high they may be.
pub fn overflowing(
    app: &App,
    k: &Kit,
    key: &'static str,
    label: &str,
    (least, most): (f32, f32),
    words: El,
) -> El {
    let mut part = col()
        .key(key)
        .w_full()
        .shrink()
        .min_h(least)
        .max_h(most)
        .scroll(ScrollSpec::default())
        .scroll_margin(ROOM)
        .on_scroll_offset_state(move |app: &mut App, at: rune::ScrollPos, tx| {
            let changed = if at.max[1] > 0.5 {
                app.overflow.insert(key)
            } else {
                app.overflow.remove(key)
            };
            if !changed {
                tx.live_only();
            }
        })
        .on_focus_within_change(move |app: &mut App, within, _: &mut rune::Tx| {
            if within {
                app.scrolling = Some(key);
            } else if app.scrolling == Some(key) {
                app.scrolling = None;
            }
        })
        .child(words);
    if app.overflow.contains(key) || app.scrolling == Some(key) {
        part = part
            .label(label.to_owned())
            .role("group")
            .focusable(true)
            .focus_ring(2.0, -2.0, k.c.border_focus);
    }
    // This wraps the part, so nothing can be added after it.
    part.scroll_bar(k)
}

/// A box the keyboard can scroll around a diff, which scrolls inside where
/// Rune's own keys don't reach. The diff's own edge would cut off its ring.
/// `rows` is the end of the path of what scrolls.
pub fn diff_box(k: &Kit, key: &str, label: &str, rows: &'static str, view: El) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .radius(k.radius.sm)
        .role("document")
        .label(label.to_owned())
        // Lines can wrap, so whether it scrolls can't be told from here.
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.border_focus)
        .on_key(move |_: &mut App, key: &KeyEvent, tx: &mut Tx| {
            if key.mods.ctrl || key.mods.alt || key.mods.cmd {
                return false;
            }
            match key.key {
                Key::PageDown => tx.scroll_page(rows, 1),
                Key::PageUp => tx.scroll_page(rows, -1),
                Key::Down => tx.scroll_by_f64(rows, None, Some(40.0)),
                Key::Up => tx.scroll_by_f64(rows, None, Some(-40.0)),
                Key::Home => tx.scroll_to_y(rows, 0.0),
                Key::End => tx.scroll_to_bottom_instant(rows),
                _ => return false,
            }
            true
        })
        .child(view)
}

/// The room to leave around what has focus when a page scrolls to it, so that
/// its ring isn't cut off.
pub const ROOM: f32 = 6.0;

/// The colors of a button that is off. Fading the whole button would also fade
/// the ring that shows it still has focus.
fn faded(k: &Kit, variant: ButtonVariant) -> ButtonSkin {
    let mut skin = ButtonSkin::for_variant(k, variant);
    let left = std::mem::replace(&mut skin.disabled_opacity, 1.0);
    let fade = |color: Color| Color {
        a: color.a * left,
        ..color
    };
    for shadow in &mut skin.shadows {
        shadow.color = fade(shadow.color);
    }
    skin.sheen = skin.sheen.map(|sheen| sheen.map(fade));
    skin.ring = skin.ring.map(|(width, color)| (width, fade(color)));
    skin.fill = fade(skin.fill);
    if variant != ButtonVariant::Contrast {
        // On a filled button the words stay easier to read as they are.
        skin.ink = fade(skin.ink);
        skin.icon = fade(skin.icon);
    }
    skin
}

/// Turning a button off without taking focus from it. Hard-disabling it would
/// hand focus, and the next press, to some other action.
pub trait Off {
    fn off(self, k: &Kit, variant: ButtonVariant, off: bool) -> Self;
}

impl Off for Button {
    fn off(self, k: &Kit, variant: ButtonVariant, off: bool) -> Self {
        let button = self.variant(variant).aria_disabled(off);
        if off {
            button.skin(faded(k, variant))
        } else {
            button
        }
    }
}

impl Off for IconButton {
    fn off(self, k: &Kit, variant: ButtonVariant, off: bool) -> Self {
        let button = self.aria_disabled(off);
        if off {
            button.skin(faded(k, variant))
        } else {
            button
        }
    }
}

/// A bar at the start of a menu's row while the keyboard is on it. The fill by
/// itself is too faint to find.
pub fn mark(k: &Kit) -> El {
    el().w(3.0)
        .h(16.0)
        .ml(-8.0)
        .mr(-6.0)
        .radius(1.5)
        .focus_fill(k.c.border_focus)
}

/// The same for the rows of a select.
pub trait Marked {
    fn marked(self, k: &Kit) -> Self;
}

impl Marked for Select {
    fn marked(self, k: &Kit) -> Self {
        let k = k.clone();
        self.option_leading(move |_| Some(mark(&k)))
    }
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
        .off(k, variant, !enabled)
        .control_size(ControlSize::Regular)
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

/// The same for something done in a project's folder. The server keeps some
/// folders closed whatever this connection may do, and gives the same code.
pub fn folder_failure(k: &Kit, failure: &Failure) -> El {
    if !failure.is("forbidden") || failure.revoked() {
        return self::failure(k, failure);
    }
    Callout::danger()
        .wrap_anywhere()
        .says(
            "Not permitted",
            "Either this connection doesn’t have that access, or the server doesn’t open this folder. It never opens a home folder, or one inside a private folder like .claude or .ssh.",
        )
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
        assert!(scrolls(&"x\n".repeat(12), 60) && scrolls(&"x".repeat(900), 60));
        assert!(!scrolls("npm run build", 60));
    }
}
