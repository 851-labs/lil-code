//! One message: what someone wrote, an agent's reply or a tool's result.

use super::{attachments, chat::Chat, tables, turns};
use crate::{App, app::Confirm, ui};
use lil_rune_core::model::{Activity, Item};
use rune::{El, Tx, col, row, text};
use rune_kit::{Collapsible, CopyButton, Kit, Markdown, MarkdownStyle, TableShrink};

/// Longer prompts start folded to this many lines.
const PROMPT_LINES: usize = 16;

/// `room` is how many columns of a table fit.
pub fn view(app: &App, chat: &Chat, item: &Item, k: &Kit, room: usize) -> El {
    match item.role.as_str() {
        "user" => prompt(app, item, k),
        "assistant" => reply(chat, item, k, room),
        "tool" => result(app, item, k),
        role => unfamiliar(item, role, k),
    }
}

fn prompt(app: &App, item: &Item, k: &Kit) -> El {
    let state = &app.features.transcript;
    let key = format!("prompt-{}", item.item_id);
    let open = state.open.contains(&key);
    // Wrapped lines aren't known here, so estimate them from the length.
    let long = item.text.lines().count() > PROMPT_LINES || item.text.len() > PROMPT_LINES * 90;
    let mut words = text(item.text.clone())
        .font(k.ty.body)
        .color(k.c.text_base)
        .wrap_anywhere()
        .selectable(true);
    if long && !open {
        words = words.max_lines(PROMPT_LINES);
    }
    let mut bubble = col()
        .max_w_frac(0.86)
        .shrink()
        .min_w(0.0)
        .px(14.0)
        .py(10.0)
        .gap(8.0)
        .radius(k.radius.lg)
        .fill(k.c.layer_02)
        .role("article")
        .label("You")
        .children(attachments::list(app, item, k));
    if !item.text.is_empty() {
        bubble = bubble.child(words);
    }
    if long {
        bubble = bubble.child(turns::quiet(
            k,
            &format!("{key}-more"),
            if open { "Show less" } else { "Show all" },
            true,
            move |app, _| app.features.transcript.toggle(&key),
        ));
    }
    row().w_full().justify_end().child(bubble)
}

fn reply(chat: &Chat, item: &Item, k: &Kit, room: usize) -> El {
    let last = chat
        .items
        .iter()
        .rev()
        .find(|other| other.turn_id == item.turn_id)
        .is_some_and(|other| other.item_id == item.item_id);
    let streaming = last
        && chat
            .turn(&item.turn_id)
            .is_some_and(|turn| turn.status.activity() == Activity::Active);
    col()
        .w_full()
        .role("article")
        .label(turns::agent(&chat.thread.agent))
        .streaming(streaming)
        .child(markdown(k, &item.item_id, &item.text, streaming, room))
}

/// More brackets, lines or bytes than this take the parser seconds, during
/// which the window can't respond.
const BRACKETS: usize = 4000;
const LINES: usize = 4000;
const BYTES: usize = 1024 * 1024;

/// Agent text. Nothing in it can load, run or open anything by itself.
fn markdown(k: &Kit, id: &str, source: &str, streaming: bool, room: usize) -> El {
    let complex = |text: &str| {
        let count = |byte: u8| text.bytes().filter(|b| *b == byte).count();
        text.len() > BYTES || count(b'[') > BRACKETS || count(b'\n') > LINES
    };
    // Writing out a table can make it much longer.
    let most = tables::Most {
        bytes: BYTES,
        lines: LINES,
    };
    let fitted = (!complex(source)).then(|| tables::fit(source, room, most));
    let Some(fitted) = fitted.flatten().filter(|text| !complex(text)) else {
        return col()
            .key(format!("plain-{id}"))
            .w_full()
            .gap(6.0)
            .child(ui::note(k, "Too complex to format, so this is plain text."))
            .child(block(k, &format!("plain-{id}-text"), "Exact text", source));
    };
    let (kit, item) = (k.clone(), id.to_owned());
    Markdown::new(fitted.into_owned())
        .key(format!("markdown-{id}"))
        .streaming(streaming)
        .selectable(true)
        // Wide code and tables wrap. Scrolling sideways would hide the end of a
        // command, and the keyboard couldn't reach it.
        .wrap_anywhere(true)
        .html_as_text(true)
        .code_frame(move |card, code| {
            // Copying gives the text as written, so say when it isn't what
            // it looks like.
            let plain = ui::visible(code.source);
            let hides = (plain != *code.source).then(|| {
                col()
                    .key("hides")
                    .w_full()
                    .pt(6.0)
                    .gap(6.0)
                    .child(ui::note(
                        &kit,
                        "This has hidden characters, and copying keeps them. Spelled out:",
                    ))
                    .child(block(&kit, "spelled", "Code", code.source))
            });
            col()
                .key(format!("code-{}", code.index))
                .w_full()
                .child(
                    // Beside the code, so it never covers the end of a line.
                    row()
                        .w_full()
                        .items_start()
                        .radius(6.0)
                        .fill(kit.c.layer_01)
                        .child(col().grow(1.0).shrink().min_w(0.0).child(card))
                        .child(
                            col().padding(6.0).child(
                                CopyButton::new(code.source.to_owned())
                                    .label("Copy code")
                                    .build(&kit)
                                    .key("copy"),
                            ),
                        ),
                )
                .children(hides)
        })
        .code_frame_key(k.dark)
        .link_help(|url| Some(ui::visible(url)))
        .link_help_key(())
        .on_link_tx(move |app: &mut App, url: &str, tx: &mut Tx| follow(app, &item, url, tx))
        .render(
            // Rune cuts off what doesn't fit, so let long words break first.
            &MarkdownStyle::from_kit(k)
                .code_block(k.c.layer_01, rune::Color::TRANSPARENT)
                .table_shrink(TableShrink::WidestFirst)
                .table_min_column(24.0),
        )
}

/// Whether a link from a conversation may leave the app.
pub fn web(url: &str) -> bool {
    let scheme = url.split_once("://").map(|(scheme, _)| scheme);
    scheme.is_some_and(|s| s.eq_ignore_ascii_case("https") || s.eq_ignore_ascii_case("http"))
        && !url.chars().any(char::is_control)
        && !host(url).is_empty()
}

fn follow(app: &mut App, item: &str, url: &str, tx: &mut Tx) {
    if !web(url) {
        return app.notify("Only web links open from a conversation.");
    }
    let chat = app.features.transcript.chat.as_ref();
    let source = chat.and_then(|chat| chat.items.iter().find(|i| i.item_id == item));
    // A name in front of the host can pass for the place it goes to.
    let bare = !authority(url).contains('@') && host(url).is_ascii();
    if bare && source.is_some_and(|item| plain(&item.text, url)) {
        if tx.open_url(url).is_err() {
            app.notify("Couldn’t open that link.");
        }
        return;
    }
    // The end of a host says who owns it, so keep that part of a long one.
    let host = ui::visible(host(url));
    let skip = host.chars().count().saturating_sub(60);
    let end: String = host.chars().skip(skip).collect();
    let cut = if skip > 0 { "…" } else { "" };
    let body = match exact(url) {
        None => format!("It goes to {cut}{end}."),
        Some(exact) => format!(
            "It goes to {cut}{end}. Letters from other alphabets can imitate a site you know. The exact address is {exact}."
        ),
    };
    let url = url.to_owned();
    app.ask(Confirm {
        title: "Open this link?".into(),
        body,
        action: "Open link".into(),
        danger: false,
        run: Box::new(move |app| app.open_link = Some(url)),
    });
}

/// The part of a web address before its path.
fn authority(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    &rest[..end]
}

/// The host in a web address, without a sign-in name in front of it.
fn host(url: &str) -> &str {
    let site = authority(url);
    site.rsplit_once('@').map_or(site, |(_, site)| site)
}

/// The address a browser looks up, when the written one uses letters beyond
/// ASCII, which can look the same as others.
fn exact(url: &str) -> Option<String> {
    let host = host(url);
    let site = host.split(':').next().unwrap_or(host);
    let unknown = || "one that no browser can open".to_owned();
    (!host.is_ascii()).then(|| idna::domain_to_ascii(site).unwrap_or_else(|_| unknown()))
}

/// Whether this link can only be a bare address, which shows where it goes. A
/// link with words of its own may show another place, and guessing what the
/// parser draws from its source isn't safe.
pub fn plain(source: &str, url: &str) -> bool {
    let written = source.contains("](") || source.contains("]:");
    // The same address can also be spelled with entities or escapes.
    if written && source.contains(['&', '\\']) {
        return false;
    }
    let mut all = source.match_indices(url).peekable();
    all.peek().is_some()
        && all.all(|(at, _)| {
            let before =
                source[..at].trim_end_matches(|c: char| c.is_whitespace() || "<>".contains(c));
            !before.ends_with("](") && !before.ends_with("]:")
        })
}

/// A tool's output, one line until it's opened.
fn result(app: &App, item: &Item, k: &Kit) -> El {
    let key = format!("result-{}", item.item_id);
    let open = app.features.transcript.open.contains(&key);
    let toggled = key.clone();
    let first = item.text.lines().find(|line| !line.trim().is_empty());
    let title = first.map_or_else(|| "No output".to_owned(), summary);
    Collapsible::new(title.clone(), open)
        .key(key.clone())
        .a11y_label(format!("Tool result: {title}"))
        .arrow_always()
        .on_toggle(move |app: &mut App| app.features.transcript.toggle(&toggled))
        .child(block(k, &format!("{key}-text"), "Tool result", &item.text))
        .build(k)
}

fn summary(line: &str) -> String {
    let mut short: String = ui::visible(line.trim()).chars().take(200).collect();
    if short.is_empty() {
        short = "Tool result".into();
    }
    short
}

/// Preformatted text that scrolls when it's long.
pub fn block(k: &Kit, key: &str, label: &str, words: &str) -> El {
    ui::block(k, key, label, ui::exact(words), 320.0, k.c.layer_01)
}

fn unfamiliar(item: &Item, role: &str, k: &Kit) -> El {
    col()
        .w_full()
        .gap(6.0)
        .role("article")
        .label("Unfamiliar message")
        .child(
            text(format!(
                "This version doesn’t recognize this kind of message ({}).",
                ui::visible(role)
            ))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .w_full()
            .wrap_anywhere(),
        )
        .child(block(
            k,
            &format!("raw-{}", item.item_id),
            "Message",
            &item.text,
        ))
}
