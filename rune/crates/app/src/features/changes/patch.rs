//! Patches from the server as rows and a diff. People decide from what they
//! read here, so nothing may hide in it: characters that wouldn't show are
//! spelled out, and a line too long to draw says so and can be opened whole.

use super::words;
use crate::{App, ui};
use lil_rune_core::protocol::FileChange;
use rune::{Color, El, Tx, col, row, text};
use rune_kit::{
    ButtonVariant, Kit, ScrollBar,
    diff::{
        Annotation, DiffRowKind, DiffRowMeta, DiffState, DiffView, FileDiff, LineKind, LineRef,
        Side, parse,
    },
};

/// The most files the server puts in one saved patch.
const LISTED: usize = 128;

/// The most bytes of one line that Rune's diff draws, after it widens tabs
/// and adds places to wrap.
const DRAWN: usize = 4096;

/// How much of a file's long lines to lay out at once, and in one piece.
const PAGE: usize = 32 * 1024;
const PIECE: usize = 2048;

/// How many files to name in a note above the diff.
const NAMED: usize = 3;

#[derive(Clone)]
pub(super) struct Entry {
    /// Exactly as the server gave it, for sending and copying.
    pub path: String,
    pub status: String,
    pub added: usize,
    pub removed: usize,
    pub binary: bool,
    /// The server kept only the name: too large, private or not text.
    pub withheld: bool,
    /// The patch stops early.
    pub cut: bool,
    /// What the server said about the patch, which on the last file can also
    /// mean that more files follow.
    truncated: bool,
    /// What became of its permissions or kind, which the lines don't show.
    pub mode: Option<String>,
    /// Some characters in it are spelled out.
    pub spelled: bool,
    /// The lines the diff can't draw to their end, by part.
    long: Vec<(usize, LineRef)>,
    /// The patch exactly as the server gave it.
    raw: String,
    /// Where it starts in the diff. A replaced file has two parts.
    first: usize,
}

impl Entry {
    /// The path as something to read.
    pub fn name(&self) -> String {
        words::name(&self.path)
    }

    /// What to know about it before trusting the diff, most telling first.
    fn cautions(&self) -> Vec<String> {
        let mut all = vec![];
        if self.spelled || self.name() != self.path {
            all.push("hidden characters".to_owned());
        }
        if !self.long.is_empty() {
            all.push("long lines".into());
        }
        if self.cut {
            all.push("cut short".into());
        }
        all.extend(self.mode.clone());
        all
    }
}

/// A parsed patch that isn't on screen yet, made away from the UI thread.
#[derive(Default)]
pub(super) struct Parsed {
    entries: Vec<Entry>,
    files: Vec<FileDiff>,
    owners: Vec<usize>,
}

/// A file's long lines, open in full.
struct Whole {
    entry: usize,
    /// How many bytes to lay out.
    shown: usize,
    /// The line whose button opened it.
    from: (usize, LineRef),
}

#[derive(Default)]
pub(super) struct Files {
    pub entries: Vec<Entry>,
    pub diff: DiffState,
    owners: Vec<usize>,
    whole: Option<Whole>,
}

/// Something `DiffView` can show for a file without lines.
fn bare(path: &str) -> FileDiff {
    FileDiff::between(Some(path.into()), Some(path.into()), "", "")
}

/// One file's patch with nothing hidden in it, and whether anything was.
/// This has to happen before parsing, which drops terminal codes and the
/// carriage return at the end of a line.
fn legible(patch: &str) -> (String, bool) {
    let lines: Vec<&str> = patch.split('\n').collect();
    let body = lines.iter().position(|line| line.starts_with("@@ "));
    let body = body.map_or(&[][..], |at| &lines[at..]);
    // Windows line endings throughout a file say nothing. Mixed ones do.
    let windows = body.iter().enumerate().all(|(index, line)| {
        let last = body
            .get(index + 1)
            .is_some_and(|next| next.starts_with('\\'));
        !line.starts_with([' ', '+', '-']) || line.ends_with('\r') || last
    });
    let mut spelled = false;
    let shown: Vec<String> = lines
        .iter()
        .map(|line| {
            let line = if windows {
                line.strip_suffix('\r').unwrap_or(line)
            } else {
                line
            };
            let shown = ui::visible(line);
            spelled |= shown != line;
            shown
        })
        .collect();
    (shown.join("\n"), spelled)
}

/// Whether the diff would stop drawing this line before its end.
fn clipped(line: &str) -> bool {
    // Nothing grows more than fourfold.
    if line.len() * 4 <= DRAWN {
        return false;
    }
    let (mut drawn, mut column) = (line.len(), 0);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        column += 1;
        if c == '\t' {
            let pad = 3 - (column - 1) % 4;
            drawn += pad;
            column += pad;
        } else if matches!(c, '.' | '(' | '[' | '/')
            && chars.peek().is_some_and(|next| !next.is_whitespace())
        {
            drawn += '\u{200B}'.len_utf8();
        }
    }
    drawn > DRAWN
}

/// Whether a line has a run that Rune wouldn't wrap and a narrow panel might
/// not fit. It would run off the edge without a sign.
fn unbroken(line: &str) -> bool {
    const FITS: usize = 20;
    line.split([' ', '\t'])
        .any(|run| run.len() > FITS && run.chars().nth(FITS).is_some())
}

/// Let the code of a row break anywhere. Rune's diff only wraps between words
/// and has no setting for this, so it reaches into the finished row.
fn breakable(mut row: El) -> El {
    row.expand_memo();
    if row.text.is_some() && row.key.as_deref() == Some("text") {
        return row.wrap_anywhere();
    }
    let children = std::mem::take(&mut row.children);
    row.children = children.into_iter().map(breakable).collect();
    row
}

fn at(file: &FileDiff) -> impl Iterator<Item = (LineRef, &rune_kit::diff::Line)> {
    file.hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter_map(|line| {
            let (side, number) = match line.new {
                Some(new) => (Side::New, new),
                None => (Side::Old, line.old?),
            };
            Some((LineRef::new(side, number), line))
        })
}

/// A change of permissions or kind, in words.
fn mode(parts: &[FileDiff]) -> Option<String> {
    let old = parts.iter().find_map(|part| part.old_mode.as_deref());
    let new = parts.iter().rev().find_map(|part| part.new_mode.as_deref());
    let kind = |mode: &str| match mode {
        "100644" => "an ordinary file".to_owned(),
        "100755" => "executable".into(),
        "120000" => "a symbolic link".into(),
        "160000" => "a submodule".into(),
        other => format!("mode {}", words::name(other)),
    };
    match (old, new) {
        (Some(old), Some(new)) if old != new => {
            Some(format!("now {} instead of {}", kind(new), kind(old)))
        }
        (None, Some(new)) if new != "100644" => Some(kind(new)),
        _ => None,
    }
}

pub(super) fn changes(changes: Vec<FileChange>) -> Parsed {
    let mut all = Parsed::default();
    for change in changes {
        all.push(change.path, change.status, change.truncated, change.patch);
    }
    all
}

/// The staged patch, which covers every file at once.
pub(super) fn staged(patch: &str, status: impl Fn(&str) -> String) -> Parsed {
    // A line of a file always follows a mark, so this can only be a header.
    const HEADER: &str = "diff --git ";
    let mut starts: Vec<usize> = patch
        .match_indices(&format!("\n{HEADER}"))
        .map(|(at, _)| at + 1)
        .collect();
    if patch.starts_with(HEADER) {
        starts.insert(0, 0);
    }
    let mut all = Parsed::default();
    for (index, start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(patch.len());
        let part = &patch[*start..end];
        let path = parse(&legible(part).0)
            .first()
            .map(|file| file.path().to_owned())
            .unwrap_or_default();
        let status = status(&path);
        all.push(path, status, false, part.to_owned());
    }
    all
}

impl Parsed {
    fn push(&mut self, path: String, status: String, truncated: bool, raw: String) {
        let (shown, spelled) = legible(&raw);
        let mut parts = parse(&shown);
        let withheld = parts.is_empty();
        if withheld {
            parts.push(bare(&path));
        }
        let mode = mode(&parts);
        let first = self.files.len();
        let mut long = vec![];
        for (index, part) in parts.iter_mut().enumerate() {
            let lines = at(part).filter(|(_, line)| clipped(&line.text));
            long.extend(lines.map(|(at, _)| (first + index, at)));
            // Git writes odd names in an escaped form that parsing undoes.
            for path in [&mut part.old_path, &mut part.new_path] {
                *path = path.as_deref().map(words::name);
            }
        }
        self.owners.extend(parts.iter().map(|_| self.entries.len()));
        self.entries.push(Entry {
            path,
            status,
            added: parts.iter().map(FileDiff::additions).sum(),
            removed: parts.iter().map(FileDiff::deletions).sum(),
            binary: parts.iter().any(|part| part.binary),
            withheld,
            cut: truncated && !withheld,
            truncated,
            mode,
            spelled,
            long,
            raw,
            first,
        });
        self.files.extend(parts);
    }
}

impl Files {
    pub fn new(parsed: Parsed) -> Self {
        let mut diff = DiffState::new(parsed.files);
        // The panel is narrow. Wrapping beats scrolling sideways here.
        diff.set_wrap(true);
        let long = parsed.entries.iter().enumerate();
        let marks = long.flat_map(|(index, entry)| {
            let at = entry.long.iter();
            at.map(move |(part, line)| Annotation::new(*part, *line, index.to_string()))
        });
        diff.set_annotations(marks.collect());
        Self {
            entries: parsed.entries,
            diff,
            owners: parsed.owners,
            whole: None,
        }
    }

    pub fn entry(&self, part: usize) -> Option<&Entry> {
        self.entries.get(*self.owners.get(part)?)
    }

    pub fn show(&mut self, entry: usize, tx: &mut Tx) {
        self.whole = None;
        if let Some(first) = self.entries.get(entry).map(|entry| entry.first) {
            self.diff.set_collapsed(first, false);
            self.diff.scroll_to_file(first, tx);
        }
    }

    /// Open a file's long lines in full.
    fn open_whole(&mut self, entry: usize, from: (usize, LineRef), tx: &mut Tx) {
        tx.focus_when_shown("whole-lines", tx.by_keys());
        self.whole = Some(Whole {
            entry,
            from,
            shown: PAGE,
        });
    }

    /// Back to the line whose button opened them.
    fn close_whole(&mut self, tx: &mut Tx) {
        let Some(open) = self.whole.take() else {
            return;
        };
        let (part, line) = open.from;
        self.diff.scroll_to_line(part, line, tx);
        tx.focus_when_shown(whole_key(part, line), tx.by_keys());
    }

    pub fn totals(&self) -> (usize, usize) {
        self.entries.iter().fold((0, 0), |(added, removed), entry| {
            (added + entry.added, removed + entry.removed)
        })
    }

    /// Whether the server may have left more files out.
    pub fn shortened(&self) -> bool {
        self.entries.len() >= LISTED || self.entries.last().is_some_and(|last| last.truncated)
    }
}

/// One letter, its words and its color. An unfamiliar status keeps its name.
pub(super) fn mark(k: &Kit, status: &str) -> (String, String, Color) {
    let (letter, words, color) = match status {
        "added" | "A" => ("A", "added", k.c.success.fg),
        "deleted" | "D" => ("D", "deleted", k.c.danger.fg),
        "modified" | "M" => ("M", "modified", k.c.warning.fg),
        "typeChanged" | "T" => ("T", "type changed", k.c.warning.fg),
        "renamed" | "R" => ("R", "renamed", k.c.info.fg),
        "copied" | "C" => ("C", "copied", k.c.info.fg),
        "conflicted" | "U" => ("U", "conflicted", k.c.danger.fg),
        "untracked" | "?" => ("?", "untracked", k.c.text_muted),
        other => return ("·".into(), words::name(other), k.c.text_muted),
    };
    (letter.into(), words.into(), color)
}

pub(super) fn letter(k: &Kit, status: &str) -> El {
    let (letter, _, color) = mark(k, status);
    text(letter)
        .font(k.ty.mono)
        .color(color)
        .w(12.0)
        .a11y_hidden()
}

pub(super) fn counts(k: &Kit, added: usize, removed: usize) -> El {
    let mut counts = row().gap(6.0).items_center();
    if added > 0 {
        counts = counts.child(
            text(format!("+{added}"))
                .font(k.ty.small)
                .color(k.c.success.fg),
        );
    }
    if removed > 0 {
        counts = counts.child(
            text(format!("−{removed}"))
                .font(k.ty.small)
                .color(k.c.danger.fg),
        );
    }
    counts
}

/// The files as a short list. Pressing one brings its diff into view.
pub(super) fn list(
    k: &Kit,
    key: &str,
    files: &Files,
    tag: impl Fn(&Entry) -> Option<&'static str>,
    press: impl Fn(&mut App, usize, &mut Tx) + Clone + 'static,
) -> El {
    let mut rows = col().w_full().px(6.0);
    for (index, entry) in files.entries.iter().enumerate() {
        let (_, status, _) = mark(k, &entry.status);
        let mut tags = entry.cautions();
        tags.extend(tag(entry).map(str::to_owned));
        let name = entry.name();
        let mut label = format!("{name}, {status}");
        if entry.binary {
            label.push_str(", binary");
        } else if entry.withheld {
            label.push_str(", contents not shown");
        } else {
            label.push_str(&format!(
                ", {} added, {} removed",
                entry.added, entry.removed
            ));
        }
        for tag in &tags {
            label.push_str(&format!(", {tag}"));
        }
        let mut line = row()
            .key(format!("{key}-{index}"))
            .role("button")
            .label(label)
            .help(name.clone())
            .w_full()
            .min_h(26.0)
            .px(6.0)
            .gap(8.0)
            .items_center()
            .radius(k.radius.sm)
            .hover_fill(k.c.hover)
            .focusable(true)
            .focus_ring(2.0, -2.0, k.c.border_focus)
            .child(letter(k, &entry.status))
            .child(
                text(name)
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .truncate_head()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            );
        // The rest are said above the diff.
        if let Some(tag) = tags.into_iter().next() {
            line = line.child(text(tag).font(k.ty.small).color(k.c.text_muted));
        }
        line = line.child(if entry.binary {
            text("Binary").font(k.ty.small).color(k.c.text_muted)
        } else {
            counts(k, entry.added, entry.removed)
        });
        let press = press.clone();
        rows = rows.child(line.on_press(move |app: &mut App, tx: &mut Tx| press(app, index, tx)));
    }
    rows.key(format!("{key}-list"))
        .scroll(rune::ScrollSpec::default())
        .scroll_margin(ui::ROOM)
        .max_h(120.0)
        .scroll_bar(k)
}

/// "3 files changed" with a total and a way to fold the list away.
pub(super) fn summary(
    k: &Kit,
    key: &str,
    files: &Files,
    open: bool,
    toggle: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let (added, removed) = files.totals();
    let label = words::count(files.entries.len(), "file", "files");
    row()
        .key(key.to_owned())
        .role("button")
        .label(format!("{label}, {added} added, {removed} removed"))
        .expanded(open)
        .w_full()
        .min_h(28.0)
        .px(12.0)
        .gap(6.0)
        .items_center()
        .hover_fill(k.c.hover)
        .focusable(true)
        .focus_ring(2.0, -2.0, k.c.border_focus)
        .child(
            rune::icon(
                if open {
                    k.glyph.chevron_down
                } else {
                    k.glyph.caret_right
                },
                12.0,
            )
            .color(k.c.text_muted),
        )
        .child(text(label).font(k.ty.small_medium).color(k.c.text_base))
        .child(row().grow(1.0))
        .child(counts(k, added, removed))
        .on_press(toggle)
}

/// The full diff of whatever files the panel holds in one place.
pub(super) fn diff(
    app: &App,
    k: &Kit,
    key: &str,
    get: fn(&App) -> &Files,
    get_mut: fn(&mut App) -> &mut Files,
    actions: impl Fn(&App, &Kit, &Entry) -> Vec<El> + 'static,
) -> El {
    let files = get(app);
    if let Some(page) = whole(k, files, get_mut) {
        return page;
    }
    let (kit, note_kit, line_kit) = (k.clone(), k.clone(), k.clone());
    let view = DiffView::new(
        move |app: &App| &get(app).diff,
        move |app: &mut App| &mut get_mut(app).diff,
    )
    .key(key.to_owned())
    .header_height(36.0)
    .scroll_bar(true)
    .header_actions(move |app: &App, part: usize| {
        let Some(entry) = get(app).entry(part) else {
            return row();
        };
        let path = entry.path.clone();
        // Rune shows a change of mode itself, but not the mode of a new file.
        let new = |file: &FileDiff| file.old_mode.is_none();
        let new = get(app).diff.files().get(part).is_some_and(new);
        let mode = entry.mode.as_ref().filter(|_| new).map(|mode| {
            text(mode.clone())
                .font(kit.ty.small)
                .color(kit.c.warning.fg)
                .truncate()
                .help_when_truncated(mode.clone())
                .shrink()
                .min_w(0.0)
        });
        row()
            .gap(2.0)
            .items_center()
            .children(mode)
            .children(actions(app, &kit, entry))
            .child(ui::icon_button(
                &kit,
                "copy-path",
                kit.glyph.copy,
                &format!("Copy path {}", entry.name()),
                move |app: &mut App, tx: &mut Tx| {
                    tx.copy(path.clone());
                    app.notify("Path copied");
                },
            ))
    })
    .file_note(move |app: &App, part: usize| {
        let words = match get(app).entry(part) {
            Some(entry) if entry.binary => "Binary file. Its contents aren’t shown.".to_owned(),
            Some(entry) if entry.withheld => {
                "Contents not shown. It’s private, too large or not plain text.".into()
            }
            Some(Entry {
                mode: Some(mode), ..
            }) => format!("No lines changed. It’s {mode}."),
            _ => "No lines changed. The file is empty, or only its name or mode changed.".into(),
        };
        text(words)
            .font(note_kit.ty.small)
            .color(note_kit.c.text_muted)
            .px(12.0)
            .py(8.0)
            .w_full()
            .wrap_anywhere()
            .role("note")
    })
    .annotation(move |app: &App, mark: &Annotation| {
        let index = mark.id.parse().unwrap_or(usize::MAX);
        let name = get(app).entries.get(index).map(Entry::name);
        let (part, at) = (mark.file, mark.at);
        row()
            .w_full()
            .px(12.0)
            .py(4.0)
            .gap(8.0)
            .items_center()
            .child(
                text("This line is cut short.")
                    .font(line_kit.ty.small)
                    .color(line_kit.c.warning.fg)
                    .role("note"),
            )
            .child(
                ui::button(
                    &line_kit,
                    &whole_key(part, at),
                    "Show it all",
                    ButtonVariant::Neutral,
                    true,
                    move |app, tx| get_mut(app).open_whole(index, (part, at), tx),
                )
                .label(format!(
                    "Show all of line {} in {}",
                    mark.at.line,
                    name.unwrap_or_default()
                )),
            )
    })
    .decorate_row(move |app: &App, meta: DiffRowMeta, el: El| {
        let line = match (meta.new_line, meta.old_line) {
            (Some(new), _) => LineRef::new(Side::New, new),
            (None, Some(old)) => LineRef::new(Side::Old, old),
            (None, None) => return el,
        };
        let code = get(app).diff.line_text(meta.file, line);
        if meta.kind == DiffRowKind::Line && code.is_some_and(unbroken) {
            breakable(el)
        } else {
            el
        }
    })
    .build(app, k);
    let notes = cautions(files);
    if notes.is_empty() {
        return view;
    }
    // Many would leave no room for the diff, so they scroll.
    let many = notes.iter().map(String::len).sum::<usize>() > 240;
    let notes = notes.into_iter().map(|words| {
        text(words)
            .font(k.ty.small)
            .color(k.c.warning.fg)
            .w_full()
            .wrap_anywhere()
            .role("note")
    });
    let mut list = col()
        .key("cautions")
        .w_full()
        .px(12.0)
        .py(6.0)
        .gap(4.0)
        .children(notes);
    if many {
        list = list
            .max_h(84.0)
            .scroll(rune::ScrollSpec::default())
            .role("group")
            .label("Warnings")
            .focusable(true)
            .focus_ring(2.0, -2.0, k.c.border_focus);
    }
    col()
        .w_full()
        .h_full()
        .child(list)
        .child(view.w_full().grow(1.0).shrink().min_h(0.0))
}

/// What the diff below can't show as it is.
fn cautions(files: &Files) -> Vec<String> {
    let named = |fits: &dyn Fn(&Entry) -> bool| {
        let names: Vec<String> = files
            .entries
            .iter()
            .filter(|entry| fits(entry))
            .map(Entry::name)
            .collect();
        match names.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            [one, rest @ ..] => Some(format!(
                "{one} and {}",
                words::count(rest.len(), "other file", "other files")
            )),
        }
    };
    let mut notes = vec![];
    if let Some(names) = named(&|entry| entry.spelled || entry.name() != entry.path) {
        notes.push(format!(
            "Hidden characters are spelled out, like \\u{{202E}}, in {names}."
        ));
    }
    if let Some(names) = named(&|entry| !entry.long.is_empty()) {
        notes.push(format!(
            "Some lines are too long to draw and are cut short in {names}. Each has a button to show it all."
        ));
    }
    let last = files.entries.last().map(|entry| entry.first);
    if let Some(names) = named(&|entry| entry.cut && Some(entry.first) != last) {
        notes.push(format!(
            "The server kept only the start of the patch for {names}."
        ));
    }
    if let Some(name) = named(&|entry| entry.cut && Some(entry.first) == last) {
        notes.push(format!(
            "The server stopped at {name}. Its patch may be cut short, and files after it may be missing."
        ));
    }
    let modes = |entry: &Entry| Some(format!("{} is {}.", entry.name(), entry.mode.as_ref()?));
    let mut modes: Vec<String> = files.entries.iter().filter_map(modes).collect();
    if modes.len() > NAMED {
        let more = words::count(modes.len() - NAMED, "more file", "more files");
        modes.truncate(NAMED);
        modes.push(format!("The same goes for {more}, marked below."));
    }
    if !modes.is_empty() {
        notes.push(modes.join(" "));
    }
    notes
}

fn whole_key(part: usize, line: LineRef) -> String {
    let side = if line.side == Side::New { "new" } else { "old" };
    format!("line-whole-{part}-{side}-{}", line.line)
}

/// Every long line of one file, to its end.
fn whole(k: &Kit, files: &Files, get_mut: fn(&mut App) -> &mut Files) -> Option<El> {
    let open = files.whole.as_ref()?;
    let entry = files.entries.get(open.entry)?;
    let raw = entry.raw.clone();
    let head = row()
        .w_full()
        .px(12.0)
        .pb(8.0)
        .gap(6.0)
        .items_center()
        .child(ui::icon_button(
            k,
            "whole-back",
            &rune_kit::glyphs::CHEVRON_LEFT,
            "Back to the diff",
            move |app: &mut App, tx: &mut Tx| get_mut(app).close_whole(tx),
        ))
        .child(
            text(format!("Long lines in {}", entry.name()))
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .truncate_head()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .role("heading")
                .level(2),
        )
        .child(ui::button(
            k,
            "whole-copy",
            "Copy patch",
            ButtonVariant::Ghost,
            true,
            move |app, tx| {
                tx.copy(raw.clone());
                app.notify("Patch copied exactly as it is, hidden characters included");
            },
        ));
    let mut page = col().w_full().px(12.0).pb(12.0).gap(8.0);
    let mut left = open.shown;
    let mut more = 0;
    for (part, at) in &entry.long {
        let line = files.diff.line_text(*part, *at).unwrap_or_default();
        if left == 0 {
            more += line.len();
            continue;
        }
        let kind = files.diff.files().get(*part).and_then(|file| {
            let mut lines = self::at(file);
            lines.find(|(found, _)| found == at).map(|(_, l)| l.kind)
        });
        let (kind, color) = match kind {
            Some(LineKind::Added) => ("added", k.c.success.fg),
            Some(LineKind::Removed) => ("removed", k.c.danger.fg),
            _ => ("not changed", k.c.text_muted),
        };
        page = page.child(
            text(format!("Line {}, {kind}", at.line))
                .font(k.ty.small_medium)
                .color(color)
                .role("heading")
                .level(3),
        );
        let mut rest = line;
        while !rest.is_empty() && left > 0 {
            let (piece, after) = rest.split_at(rest.floor_char_boundary(PIECE));
            page = page.child(
                text(piece.to_owned())
                    .font(k.ty.mono)
                    .color(k.c.text_base)
                    .selectable(true)
                    .w_full()
                    .wrap_anywhere(),
            );
            left = left.saturating_sub(piece.len());
            rest = after;
        }
        more += rest.len();
    }
    if more > 0 {
        page = page.child(
            row()
                .key("whole-rest")
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text(format!("{} KB more", more.div_ceil(1024)))
                        .font(k.ty.small)
                        .color(k.c.warning.fg)
                        .role("note"),
                )
                .child(ui::button(
                    k,
                    "whole-more",
                    "Show more",
                    ButtonVariant::Neutral,
                    true,
                    move |app, _| {
                        app.pass("whole-more", "whole-lines");
                        if let Some(whole) = &mut get_mut(app).whole {
                            whole.shown += PAGE;
                        }
                    },
                )),
        );
    }
    let children = page
        .key("whole-lines")
        .role("group")
        .label(format!("Long lines in {}", entry.name()))
        .focusable(true)
        .focus_ring(2.0, -2.0, k.c.border_focus)
        .scroll(rune::ScrollSpec::default())
        .scroll_margin(ui::ROOM)
        .scroll_bar(k)
        .grow(1.0)
        .shrink()
        .min_h(0.0);
    Some(col().w_full().h_full().child(head).child(children))
}

#[cfg(test)]
impl Files {
    pub fn new_line(&self, entry: usize, line: u32) -> Option<&str> {
        let part = self.entries.get(entry)?.first;
        self.diff.line_text(part, LineRef::new(Side::New, line))
    }
}
