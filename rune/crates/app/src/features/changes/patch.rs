//! Patches from the server as rows and a diff.

use super::words;
use crate::{App, ui};
use lil_rune_core::protocol::FileChange;
use rune::{Color, El, Tx, col, row, text};
use rune_kit::{
    Kit, ScrollBar,
    diff::{DiffState, DiffView, FileDiff, parse},
};

/// The most files the server puts in one saved patch.
const LISTED: usize = 128;

#[derive(Clone)]
pub(super) struct Entry {
    pub path: String,
    pub status: String,
    pub added: usize,
    pub removed: usize,
    pub binary: bool,
    /// The server kept only the name: too large, private or not text.
    pub withheld: bool,
    /// The patch stops early.
    pub cut: bool,
    /// Where it starts in the diff. A replaced file has two parts.
    first: usize,
}

/// A parsed patch that isn't on screen yet, made away from the UI thread.
#[derive(Default)]
pub(super) struct Parsed {
    entries: Vec<Entry>,
    files: Vec<FileDiff>,
    owners: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Files {
    pub entries: Vec<Entry>,
    pub diff: DiffState,
    owners: Vec<usize>,
}

/// Something `DiffView` can show for a file without lines.
fn bare(path: &str) -> FileDiff {
    FileDiff::between(Some(path.into()), Some(path.into()), "", "")
}

pub(super) fn changes(changes: Vec<FileChange>) -> Parsed {
    let mut all = Parsed::default();
    for change in changes {
        let mut parts = parse(&change.patch);
        let withheld = parts.is_empty();
        if withheld {
            parts.push(bare(&change.path));
        }
        all.push(
            change.path,
            change.status,
            withheld,
            change.truncated && !withheld,
            parts,
        );
    }
    all
}

/// The staged patch, which covers every file at once.
pub(super) fn staged(patch: &str, status: impl Fn(&str) -> String) -> Parsed {
    let mut all = Parsed::default();
    for file in parse(patch) {
        let path = file.path().to_owned();
        let status = status(&path);
        all.push(path, status, false, false, vec![file]);
    }
    all
}

impl Parsed {
    fn push(
        &mut self,
        path: String,
        status: String,
        withheld: bool,
        cut: bool,
        parts: Vec<FileDiff>,
    ) {
        self.owners.extend(parts.iter().map(|_| self.entries.len()));
        self.entries.push(Entry {
            path,
            status,
            added: parts.iter().map(FileDiff::additions).sum(),
            removed: parts.iter().map(FileDiff::deletions).sum(),
            binary: parts.iter().any(|part| part.binary),
            withheld,
            cut,
            first: self.files.len(),
        });
        self.files.extend(parts);
    }
}

impl Files {
    pub fn new(parsed: Parsed) -> Self {
        let mut diff = DiffState::new(parsed.files);
        // The panel is narrow. Wrapping beats scrolling sideways here.
        diff.set_wrap(true);
        Self {
            entries: parsed.entries,
            diff,
            owners: parsed.owners,
        }
    }

    pub fn entry(&self, part: usize) -> Option<&Entry> {
        self.entries.get(*self.owners.get(part)?)
    }

    pub fn show(&mut self, entry: usize, tx: &mut Tx) {
        if let Some(first) = self.entries.get(entry).map(|entry| entry.first) {
            self.diff.set_collapsed(first, false);
            self.diff.scroll_to_file(first, tx);
        }
    }

    pub fn totals(&self) -> (usize, usize) {
        self.entries.iter().fold((0, 0), |(added, removed), entry| {
            (added + entry.added, removed + entry.removed)
        })
    }

    /// Whether the server may have left more files out.
    pub fn shortened(&self) -> bool {
        self.entries.len() >= LISTED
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
        other => ("·", other, k.c.text_muted),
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
        let tag = tag(entry);
        let mut label = format!("{}, {status}", entry.path);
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
        if let Some(tag) = tag {
            label.push_str(&format!(", {tag}"));
        }
        let mut line = row()
            .key(format!("{key}-{index}"))
            .role("button")
            .label(label)
            .help(entry.path.clone())
            .w_full()
            .min_h(26.0)
            .px(6.0)
            .gap(8.0)
            .items_center()
            .radius(k.radius.sm)
            .hover_fill(k.c.hover)
            .child(letter(k, &entry.status))
            .child(
                text(entry.path.clone())
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .truncate_head()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            );
        if let Some(tag) = tag {
            line = line.child(text(tag).font(k.ty.small).color(k.c.text_faint));
        }
        line = line.child(if entry.binary {
            text("Binary").font(k.ty.small).color(k.c.text_faint)
        } else {
            counts(k, entry.added, entry.removed)
        });
        let press = press.clone();
        rows = rows.child(line.on_press(move |app: &mut App, tx: &mut Tx| press(app, index, tx)));
    }
    rows.key(format!("{key}-list"))
        .scroll(rune::ScrollSpec::default())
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
        .child(
            rune::icon(
                if open {
                    k.glyph.chevron_down
                } else {
                    k.glyph.caret_right
                },
                12.0,
            )
            .color(k.c.text_faint),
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
    let (kit, note_kit) = (k.clone(), k.clone());
    DiffView::new(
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
        row()
            .gap(2.0)
            .children(actions(app, &kit, entry))
            .child(ui::icon_button(
                &kit,
                "copy-path",
                kit.glyph.copy,
                &format!("Copy path {path}"),
                move |app: &mut App, tx: &mut Tx| {
                    tx.copy(path.clone());
                    app.notify("Path copied");
                },
            ))
    })
    .file_note(move |app: &App, part: usize| {
        let words = match get(app).entry(part) {
            Some(entry) if entry.binary => "Binary file. Its contents aren’t shown.",
            Some(entry) if entry.withheld => {
                "Contents not shown. It’s private, too large or not plain text."
            }
            _ => "No lines changed. The file is empty, or only its name or mode changed.",
        };
        text(words)
            .font(note_kit.ty.small)
            .color(note_kit.c.text_muted)
            .px(12.0)
            .py(8.0)
            .w_full()
            .wrap()
            .role("note")
    })
    .build(app, k)
}
