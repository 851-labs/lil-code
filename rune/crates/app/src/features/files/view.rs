//! The panel: a tree with search, the open file, and what to do when either
//! can't be shown. A narrow panel shows one at a time.

use super::{
    Block, browse,
    browse::{Kind, Node},
    doc::{self, Disk, Doc, View},
    place,
    search::{self, Hit},
};
use crate::choices::Choices;
use crate::ui::Says as _;
use crate::{App, Section, ui};
use lil_rune_core::Failure;
use rune::{Align, Cx, El, Icon, KeyEvent, Tx, col, el, row, text};
use rune_kit::{
    ButtonVariant, Callout, CodeEditor, Divider, Kit, SelectAppearance, SelectOption, Spinner,
    TextInput, Tree, TreeItem, diff::DiffView, file_icon,
};

/// From this width the tree stays beside the file.
const WIDE: f32 = 640.0;
const TREE: f32 = 232.0;

static BACK: Icon = Icon {
    name: "files-back",
    view: 16.0,
    body: r#"<path d="M9.5 4L5.5 8L9.5 12" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static REFRESH: Icon = Icon {
    name: "files-refresh",
    view: 16.0,
    body: r#"<path d="M12.9 6.2A5.2 5.2 0 1 0 13.2 8.8M13 3V6.2H9.8" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static REVERT: Icon = Icon {
    name: "files-revert",
    view: 16.0,
    body: r#"<path d="M5.5 3.5L2.5 6.5L5.5 9.5M2.8 6.5H9.5A3.5 3.5 0 0 1 9.5 13H6.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub fn pane(app: &App, k: &Kit, _: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let checkout = match place(app) {
        Ok(checkout) => checkout,
        Err(block) => return blocked(app, k, &block),
    };
    let state = &app.features.files;
    let body = if state.checkout.as_ref() != Some(&checkout) {
        ui::loading(k, "Loading files")
    } else if app.panel_width() >= WIDE {
        let file = match &state.doc {
            Some(doc) => file(app, doc, true, k),
            None => ui::empty(k, "No file open", "Choose a file to read or edit it."),
        };
        row()
            .w_full()
            .h_full()
            .items_stretch()
            .child(browser(app, k, layer).w(TREE).shrink_by(0.0))
            .child(el().w(1.0).h_full().fill(k.c.border_weak))
            .child(file.grow(1.0).shrink().min_w(0.0))
    } else {
        match &state.doc {
            Some(doc) => file(app, doc, false, k),
            None => browser(app, k, layer),
        }
    };
    // The panel can appear, or its conversation arrive, without the shell
    // telling features. A new key means a new layout, which loads it.
    let key = format!(
        "files-{}-{}",
        checkout.project,
        checkout.thread.as_deref().unwrap_or_default()
    );
    col()
        .key(key)
        .w_full()
        .h_full()
        .on_layout(|app: &mut App, _| super::settle(app))
        .child(body.grow(1.0).shrink().min_h(0.0))
}

// Why there's nothing to browse

fn blocked(app: &App, k: &Kit, block: &Block) -> El {
    let settings = |label: &str| {
        ui::button(
            k,
            "files-projects",
            label,
            ButtonVariant::Neutral,
            true,
            |app, _| app.open_settings(Section::Projects),
        )
    };
    let (title, detail, action) = match block {
        Block::NoProject => (
            "No project",
            "This conversation isn’t in a project, so it has no files.",
            None,
        ),
        Block::Denied(Failure::NotPermitted(_)) => (
            "No file access",
            "This connection can’t read this project’s files. Connect with a token that may read files in this project.",
            None,
        ),
        Block::Denied(failure) => {
            return col()
                .w_full()
                .padding(12.0)
                .child(ui::folder_failure(k, failure));
        }
        Block::NoFolder => (
            "No folder on this device",
            "This project isn’t set up here. Choose its folder in project settings.",
            Some(settings("Project settings")),
        ),
        Block::Untrusted => (
            "This project isn’t trusted",
            "Lil Code opens files only in folders you trust. If you trust this one, turn that on in project settings.",
            Some(settings("Project settings")),
        ),
        Block::Elsewhere => (
            "On another device",
            "This conversation’s worktree is on the computer that runs it. Open it there to see its files.",
            None,
        ),
        Block::NoWorktree => (
            "No worktree",
            "This conversation’s worktree isn’t ready yet, or it was removed.",
            None,
        ),
        Block::Unknown(kind) => {
            let words = format!(
                "This build doesn’t know the location “{}”. Update Lil Code to see its files.",
                ui::visible(kind)
            );
            return message(app, k, "Unknown location", &words, None);
        }
    };
    message(app, k, title, detail, action)
}

fn message(app: &App, k: &Kit, title: &str, detail: &str, action: Option<El>) -> El {
    let kept = super::edited(app).first().map(|path| {
        let words = format!(
            "Your unsaved edits to {} are kept.",
            ui::visible(browse::name(path))
        );
        line(k, &words).role("status")
    });
    col()
        .w_full()
        .h_full()
        .center()
        .gap(12.0)
        .padding(24.0)
        .child(
            col()
                .items_center()
                .gap(6.0)
                .child(
                    text(title.to_owned())
                        .font(k.ty.body_medium)
                        .color(k.c.text_base),
                )
                .child(line(k, detail)),
        )
        .children(kept)
        .children(action)
}

/// Centered explanation text.
fn line(k: &Kit, words: &str) -> El {
    text(words.to_owned())
        .font(k.ty.ui)
        .color(k.c.text_muted)
        .max_w(340.0)
        .align(Align::Center)
        .wrap_anywhere()
}

/// When a file takes the list's place, the way back is the first thing there.
fn follow(app: &App, tx: &mut Tx) {
    if app.panel_width() < WIDE && app.features.files.doc.is_some() {
        tx.focus_when_shown("files-close", tx.by_keys());
    }
}

// Browsing

fn browser(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.files;
    let mut field = TextInput::new(&state.search.edit)
        .placeholder("Search in files")
        .label("Search in files")
        .leading_icon(k.glyph.search)
        .on_edit(|app: &mut App| &mut app.features.files.search.edit)
        .on_change(|app: &mut App, _| search::edited(app))
        .on_submit(|app: &mut App, _: &mut Tx| search::run(app));
    if !state.search.edit.text.is_empty() {
        field = field.clear_button().on_action(|app: &mut App, tx| {
            tx.focus("files-search", tx.by_keys());
            app.features.files.search.edit.replace_text("");
            search::edited(app);
        });
    }
    let field = field.build(k).key("files-search");
    let head = row()
        .w_full()
        .center_y()
        .gap(4.0)
        .px(10.0)
        .child(field.grow(1.0).shrink().min_w(0.0))
        .child(ui::icon_button(
            k,
            "files-refresh",
            &REFRESH,
            "Refresh files",
            |app, _| super::reload(app),
        ));
    let body = if let Some(failure) = &state.halted {
        halted(app, k, failure)
    } else if state.search.active() {
        results(app, k, layer)
    } else {
        folders(app, k)
    };
    col()
        .key("files-browser")
        .h_full()
        .w_full()
        .gap(6.0)
        .child(head)
        .child(whereabouts(app, k))
        .child(body.w_full().grow(1.0).shrink().min_h(0.0))
}

/// Which folder this is.
fn whereabouts(app: &App, k: &Kit) -> El {
    let project = app.on_project();
    let name = project
        .and_then(|id| app.project(id))
        .map_or("Project".into(), |p| ui::visible(&p.name));
    let state = &app.features.files;
    let worktree = state.checkout.as_ref().is_some_and(|c| c.thread.is_some());
    let words = if worktree {
        format!("{name}, this conversation’s worktree")
    } else if app.thread().is_some_and(|thread| !app.owns(thread)) {
        format!("{name}, the copy on this device")
    } else {
        name
    };
    row().w_full().px(14.0).child(
        text(words.clone())
            .font(k.ty.small)
            .color(k.c.text_muted)
            .shrink()
            .min_w(0.0)
            .truncate()
            .help_when_truncated(words),
    )
}

fn halted(app: &App, k: &Kit, failure: &Failure) -> El {
    let project = (app.features.files.checkout.as_ref()).map(|at| at.project.as_str());
    let cost = project.map_or("", |project| app.renewal_cost(project));
    let resume = ui::button(
        k,
        "files-resume",
        "Continue",
        ButtonVariant::Neutral,
        true,
        |app, _| {
            let next = match &app.features.files.doc {
                Some(_) => "files-close",
                None => "files-search",
            };
            app.pass("files-resume", next);
            super::resume(app);
        },
    );
    col().w_full().padding(10.0).child(
        Callout::danger().wrap_anywhere()
.says("File access ended", format!(
                "{failure}. The project’s folder or trust may have changed. Check it, then continue.{cost}"
            ))
            .child(row().child(resume))
            .build(k)
            .role("alert"),
    )
}

fn folders(app: &App, k: &Kit) -> El {
    let state = &app.features.files;
    if let Some(failure) = state.browse.failure() {
        if failure.is("untrusted") {
            return blocked(app, k, &Block::Untrusted);
        }
        return col()
            .w_full()
            .padding(12.0)
            .gap(10.0)
            .child(ui::folder_failure(k, failure))
            .child(row().key("files-again-row").child(ui::button(
                k,
                "files-again",
                "Try again",
                ButtonVariant::Neutral,
                !state.browse.busy(),
                |app, _| {
                    app.pass("files-again", "files-refresh");
                    super::reload(app);
                },
            )));
    }
    if !state.browse.loaded() {
        return ui::loading(k, "Loading files");
    }
    let c = k.c;
    let open = state.doc.as_ref();
    let dirty = open.filter(|doc| doc.dirty()).map(|doc| doc.path.clone());
    let current = open.map(|doc| doc.path.clone());
    let tree = Tree::new(
        |app: &App| &app.features.files.browse.tree,
        |app: &mut App| &mut app.features.files.browse.tree,
        Node::label,
    )
    .name("Files")
    .row(move |node: &Node, row| {
        let item = TreeItem::new(node.name.clone());
        match node.kind {
            Kind::Folder => item.icon(if row.expanded == Some(true) {
                &rune_kit::glyphs::FOLDER_OPEN
            } else {
                &rune_kit::glyphs::FOLDER
            }),
            Kind::File(_) => {
                let item = item.icon(file_icon(&node.name));
                if dirty.as_deref() == Some(node.path.as_str()) {
                    item.dot(c.icon_accent)
                } else if current.as_deref() == Some(node.path.as_str()) {
                    item.icon_color(c.icon_accent)
                } else {
                    item
                }
            }
            Kind::More | Kind::Failed => item.label_color(c.text_accent),
            Kind::Unknown => item
                .icon(&rune_kit::glyphs::FILE)
                .label_color(c.text_muted)
                .badge("Unknown"),
            Kind::Loading | Kind::Empty | Kind::Cut => item.label_color(c.text_muted),
        }
    })
    .open_on_click(true)
    .on_open(|app: &mut App, id, tx| {
        browse::pressed(app, id);
        follow(app, tx);
    })
    .on_toggle(|app: &mut App, id, open, _| browse::toggled(app, id, open))
    .scroll_bar(true)
    .build(app, k);
    col()
        .w_full()
        .px(6.0)
        .child(tree.grow(1.0).shrink().min_h(0.0))
}

fn results(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let search = &app.features.files.search;
    let mut page = col().w_full().gap(6.0);
    let mut folders = app.features.files.browse.known();
    // One that was removed meanwhile is still where the search looks.
    folders.extend(
        search
            .folder
            .as_deref()
            .filter(|now| !folders.contains(now)),
    );
    if !folders.is_empty() {
        let mut options = vec![SelectOption::new("", "Everywhere")];
        options.extend(
            folders
                .iter()
                .map(|path| SelectOption::new(*path, ui::visible(path))),
        );
        page = page.child(
            row().key("files-folder").w_full().px(10.0).child(
                Choices::options("files-within", options)
                    .label("Look in")
                    .appearance(SelectAppearance::Field)
                    .fill()
                    .current(Some(search.folder.as_deref().unwrap_or_default()))
                    .open_state(&search.menu, |app: &mut App| {
                        &mut app.features.files.search.menu
                    })
                    .on_choose(|app: &mut App, id: &str, _: &mut Tx| {
                        search::within(app, (!id.is_empty()).then(|| id.to_owned()));
                    })
                    .build(k, layer),
            ),
        );
    }
    page.child(
        found(app, k)
            .key("files-found")
            .grow(1.0)
            .shrink()
            .min_h(0.0),
    )
}

fn found(app: &App, k: &Kit) -> El {
    let search = &app.features.files.search;
    if let Some(failure) = &search.failure {
        return col()
            .w_full()
            .padding(12.0)
            .child(ui::folder_failure(k, failure));
    }
    let Some(found) = &search.found else {
        return ui::loading(k, "Searching");
    };
    let mut words = match found.count {
        0 => "No matches".to_owned(),
        1 => "1 match".to_owned(),
        count => format!("{count} matches"),
    };
    if found.truncated {
        words += ". There may be more. Try more exact text";
    } else if found.count == 0 {
        words +=
            ". Search is case-sensitive, looks inside files and skips private names such as .env";
    }
    let status = row()
        .w_full()
        .items_start()
        .gap(6.0)
        .px(14.0)
        .children(search.busy().then(|| Spinner::new().build(k)))
        .child(
            text(words)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .shrink()
                .min_w(0.0)
                .wrap_anywhere(),
        )
        .role("status");
    let query = found.query.clone();
    let c = k.c;
    let tree = Tree::new(
        |app: &App| &app.features.files.search.hits,
        |app: &mut App| &mut app.features.files.search.hits,
        Hit::label,
    )
    .name("Search results")
    .row(move |hit: &Hit, _| match hit.spot {
        None => TreeItem::new(hit.label.clone()).icon(file_icon(browse::name(&hit.path))),
        Some(spot) => TreeItem::new(hit.label.clone())
            .highlight(query.clone())
            .label_color(c.text_muted)
            .badge(spot.line.to_string()),
    })
    .open_on_click(true)
    .on_open(|app: &mut App, id, tx| {
        search::pressed(app, id);
        follow(app, tx);
    })
    .scroll_bar(true)
    .build(app, k);
    col().w_full().gap(6.0).child(status).child(
        col()
            .w_full()
            .px(6.0)
            .child(tree.grow(1.0).shrink().min_h(0.0))
            .grow(1.0)
            .shrink()
            .min_h(0.0),
    )
}

// The open file

fn file(app: &App, doc: &Doc, wide: bool, k: &Kit) -> El {
    let writable = doc::can_write(app);
    let body = match &doc.view {
        View::Text => match &doc.compare {
            Some(compare) if compare.ready => comparison(app, k),
            Some(_) => ui::loading(k, "Comparing"),
            None => editor(doc, app.features.files.room, writable, k),
        },
        other => stand_in(app, doc, other, k),
    };
    // Beside the tree, the tree's side already says this.
    let ended = app.features.files.halted.as_ref().filter(|_| !wide);
    col()
        .key("files-open")
        .w_full()
        .h_full()
        // Keyed, so a banner that appears while typing doesn't take the
        // editor's focus or scroll position.
        .child(header(app, doc, wide, writable, k).key("files-head"))
        .child(Divider::horizontal().build(k).key("files-rule"))
        .children(ended.map(|failure| halted(app, k, failure).key("files-halted")))
        .children(banner(app, doc, writable, k).map(|el| el.key("files-notice")))
        .child(
            col()
                .key("files-body")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .child(body.w_full().grow(1.0).shrink().min_h(0.0)),
        )
        .children((doc.view == View::Text).then(|| footer(app, doc, writable, k).key("files-foot")))
}

fn header(app: &App, doc: &Doc, wide: bool, writable: bool, k: &Kit) -> El {
    let path = ui::visible(&doc.path);
    let mut title = col().grow(1.0).shrink().min_w(0.0).child(
        text(doc.title())
            .font(k.ty.ui_medium)
            .color(k.c.text_base)
            .w_full()
            .truncate_middle()
            .help_when_truncated(path.clone()),
    );
    if let Some(folder) = doc.folder() {
        title = title.child(
            text(folder)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w_full()
                .truncate_head()
                .help_when_truncated(path),
        );
    }
    let (glyph, words) = if wide {
        (k.glyph.close, "Close file")
    } else {
        (&BACK, "Back to files")
    };
    let mut head = row().w_full().center_y().gap(6.0).px(10.0).py(6.0);
    let leave = ui::icon_button(k, "files-close", glyph, words, |app, _| doc::close(app));
    let (before, after) = if wide {
        (el().w(2.0), Some(leave))
    } else {
        (leave, None)
    };
    head = head.child(before).child(title);
    if doc.view == View::Text && writable && doc.compare.is_none() {
        if doc.dirty() {
            head = head.child(ui::icon_button(
                k,
                "files-revert",
                &REVERT,
                "Discard edits",
                |app, _| doc::revert(app),
            ));
        }
        let gone = matches!(&doc.disk, Some(Disk::Deleted | Disk::Unreadable(_)));
        let halted = app.features.files.halted.is_some();
        let ready = doc.dirty() && !doc.saving() && !gone && !halted && !doc.unsure(app);
        let words = if doc.saving() { "Saving…" } else { "Save" };
        head = head.child(ui::button(
            k,
            "files-save",
            words,
            if ready {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Neutral
            },
            ready,
            |app, tx| {
                // Saving turns this button off.
                if let Some(doc) = &app.features.files.doc {
                    tx.focus(doc.editor(), tx.by_keys());
                }
                doc::save(app);
            },
        ));
    }
    head.children(after)
}

fn editor(doc: &Doc, room: f32, writable: bool, k: &Kit) -> El {
    let editor = CodeEditor::new(&doc.edit)
        .key(doc.editor())
        .language_opt(doc.language.map(str::to_owned))
        .label(format!("Contents of {}", doc.title()))
        .description(LEAVING)
        .plain()
        .height(room.max(120.0))
        .scroll_bar(true)
        .reveal_caret_on_focus(true)
        .read_only(!writable)
        .on_edit_opt(|app: &mut App| app.features.files.doc.as_mut().map(|doc| &mut doc.edit))
        .on_change(|app: &mut App, _: &mut Tx| {
            if let Some(doc) = &mut app.features.files.doc {
                doc.scan();
            }
        })
        .on_key(|app: &mut App, key: &KeyEvent, _| {
            let save = key.is_command('s') && !key.mods.shift && !key.mods.alt;
            if save {
                doc::save(app);
            }
            save
        })
        .build(k);
    col()
        .key(format!("files-text-{}", doc.mount))
        .w_full()
        .child(editor)
        .on_layout(|app: &mut App, rect| app.features.files.room = rect[3])
}

/// Tab indents, so say how to go on by keyboard.
const LEAVING: &str = "Press Escape, then Tab to leave the text";

fn footer(app: &App, doc: &Doc, writable: bool, k: &Kit) -> El {
    let words = if !writable {
        "Read only. This connection may not change files."
    } else if doc.saving() {
        "Saving…"
    } else if doc.unsure(app) {
        "Not confirmed"
    } else if let Some(disk) = &doc.disk {
        match disk {
            Disk::Changed { .. } => "Changed on disk",
            Disk::Deleted => "Deleted on disk",
            Disk::Unreadable(_) => "Can’t read the file on disk",
        }
    } else if doc.dirty() {
        "Edited"
    } else {
        "Saved"
    };
    let line = |words: String| {
        text(words)
            .font(k.ty.small)
            .color(k.c.text_muted)
            .w_full()
            .wrap_anywhere()
    };
    // The editor shows text as it's drawn, which these can change.
    let theirs = doc.compare.as_ref().and_then(|compare| compare.hidden);
    let hidden = match (doc.hidden, theirs) {
        (Some(at), _) => Some(("This text", at)),
        (None, Some(at)) => Some(("The version on disk", at)),
        (None, None) => None,
    };
    let hidden = hidden.map(|(whose, at)| {
        line(format!(
            "{whose} has hidden or direction-changing characters, first on line {at}. It may not read the way it looks."
        ))
        .key("files-hidden")
    });
    col()
        .w_full()
        .px(12.0)
        .py(5.0)
        .gap(2.0)
        .role("status")
        .children(hidden)
        .child(line(words.into()).key("files-state"))
        // The field says this too.
        .children(writable.then(|| line(LEAVING.into()).key("files-leave").a11y_hidden()))
}

/// What the person has to know before saving, most serious first.
fn banner(app: &App, doc: &Doc, writable: bool, k: &Kit) -> Option<El> {
    if doc.view != View::Text {
        return None;
    }
    let action = |key: &str, label: &str, on: bool, press: fn(&mut App)| {
        ui::button(k, key, label, ButtonVariant::Neutral, on, move |app, _| {
            press(app)
        })
    };
    let mut actions = vec![];
    let callout = if doc.unsure(app) {
        let folder = doc.folder().unwrap_or("the project folder".into());
        let backup = format!(
            "Look in {folder} for a hidden file that starts with .lil-code- and keep anything you need from it."
        );
        let state = match &doc.disk {
            _ if !doc.looked => "Reading the file on disk to see what happened.",
            _ if !doc.dirty() => "The file on disk matches your text.",
            Some(Disk::Deleted) => "The file is no longer on disk. Your text is still here.",
            Some(_) => "The file on disk has different text. Yours is still here.",
            None => "The file on disk doesn’t have your edits yet. They’re still here.",
        };
        if matches!(doc.disk, Some(Disk::Changed { .. })) {
            actions.push(action(
                "files-compare",
                "Compare",
                doc.compare.is_none(),
                doc::compare,
            ));
        }
        actions.push(action(
            "files-checked",
            "I checked both files",
            doc.looked,
            doc::checked,
        ));
        Callout::warning().wrap_anywhere().says(
            "This save wasn’t confirmed",
            format!("{state} {backup} You can save again after that."),
        )
    } else if doc.compare.is_some() {
        let ready = doc.compare.as_ref().is_some_and(|compare| compare.ready);
        actions.push(ui::button(
            k,
            "files-save-mine",
            "Save my version",
            ButtonVariant::Contrast,
            ready && writable && !doc.saving(),
            |app, _| doc::save_mine(app),
        ));
        actions.push(action(
            "files-theirs",
            "Use disk version",
            true,
            doc::revert,
        ));
        actions.push(action(
            "files-keep",
            "Keep editing",
            true,
            doc::keep_editing,
        ));
        Callout::info().wrap_anywhere().says(
            "Compare with the disk",
            "Removed lines (red) are on disk now. Added lines (green) are yours. Saving replaces the disk version.",
        )
    } else {
        match &doc.disk {
            Some(Disk::Changed { .. }) => {
                actions.push(action("files-compare", "Compare", true, doc::compare));
                actions.push(action(
                    "files-theirs",
                    "Use disk version",
                    true,
                    doc::revert,
                ));
                Callout::warning().wrap_anywhere().says(
                    "Changed on disk",
                    "Something else changed this file. Your edits are still here. Compare them before you save.",
                )
            }
            Some(Disk::Deleted) => {
                actions.push(copy(k));
                Callout::warning().wrap_anywhere().says(
                    "Deleted on disk",
                    "Your text is still here, but Lil Code can’t create files. Copy it if you want to keep it.",
                )
            }
            Some(Disk::Unreadable(failure)) => {
                actions.push(copy(k));
                Callout::warning().wrap_anywhere().says(
                    "Can’t read the file on disk",
                    format!("{failure}. Your text is still here."),
                )
            }
            None => return failed(doc, k),
        }
    };
    let mut buttons = row().gap(8.0).flex_wrap();
    for button in actions {
        buttons = buttons.child(button);
    }
    Some(
        col().w_full().padding(10.0).child(
            callout
                .child(buttons.key("buttons"))
                .build(k)
                .key("files-banner")
                .role("alert"),
        ),
    )
}

/// The last save didn't happen, and the server said so.
fn failed(doc: &Doc, k: &Kit) -> Option<El> {
    let failure = doc
        .failure
        .as_ref()
        .filter(|failure| !failure.uncertain())?;
    let words = match failure.code() {
        Some("busy") => (
            "The folder is in use",
            "A turn or a terminal is using this folder. Your edits are still here. Save again when it finishes.",
        ),
        Some("file_changed") => (
            "Save again",
            "The file was replaced on disk, but its text is the same. Your edits are still here.",
        ),
        _ => {
            return Some(
                col()
                    .w_full()
                    .padding(10.0)
                    .child(ui::folder_failure(k, failure)),
            );
        }
    };
    let callout = Callout::warning().wrap_anywhere().says(words.0, words.1);
    Some(
        col()
            .w_full()
            .padding(10.0)
            .child(callout.build(k).key("files-banner").role("alert")),
    )
}

fn copy(k: &Kit) -> El {
    ui::button(
        k,
        "files-copy",
        "Copy my text",
        ButtonVariant::Neutral,
        true,
        |app, tx| {
            if let Some(doc) = &app.features.files.doc {
                tx.copy(&doc.edit.text);
                app.notify("Copied your text");
            }
        },
    )
}

fn comparison(app: &App, k: &Kit) -> El {
    let view = DiffView::new(
        |app: &App| &app.features.files.sheet.0,
        |app: &mut App| &mut app.features.files.sheet.0,
    )
    .key("files-diff")
    .scroll_bar(true)
    .build(app, k);
    let label = "Your text next to the file on disk";
    // Its scroll bar wraps it.
    let rows = "files-diff/scroll-scroll-area/scroll";
    // Inside its edge, because it fills the panel.
    ui::diff_box(k, "files-compared", label, rows, view)
        .h_full()
        .padding(3.0)
        .focus_ring(2.0, -2.0, k.c.border_focus)
}

/// Why the file's text isn't on screen.
fn stand_in(app: &App, doc: &Doc, view: &View, k: &Kit) -> El {
    let image = matches!(
        doc.path
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "bmp" | "tiff" | "avif" | "heic")
    );
    let again = || {
        ui::button(
            k,
            "files-check",
            "Check again",
            ButtonVariant::Neutral,
            !app.features.files.reads.reading(),
            |app, _| doc::read(app),
        )
    };
    match view {
        View::Text | View::Loading => ui::loading(k, "Opening file"),
        View::Missing => message(
            app,
            k,
            "This file is gone",
            "It was moved or deleted. It opens again if it comes back.",
            None,
        ),
        View::TooLarge => message(
            app,
            k,
            "Too large to open",
            "Lil Code opens text files up to 256 KiB. Open this one in another app.",
            Some(again()),
        ),
        View::Binary if image => message(
            app,
            k,
            "No image preview",
            "The server only shares text, so images can’t be shown here. Open it in another app.",
            Some(again()),
        ),
        View::Binary => message(
            app,
            k,
            "Not a text file",
            "Lil Code opens UTF-8 text. Open this one in another app.",
            Some(again()),
        ),
        View::Failed(failure) => col()
            .w_full()
            .padding(12.0)
            .gap(10.0)
            .child(ui::folder_failure(k, failure))
            .child(row().child(again())),
    }
}
