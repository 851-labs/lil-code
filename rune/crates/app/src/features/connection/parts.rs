//! Pieces that setup and settings share.

use super::{
    connect,
    problem::{Advice, Doing, Fix, advice},
};
use crate::ui::{Aside as _, Says as _};
use crate::{App, Route, Section, app::Confirm, ui};
use rune::{Color, El, FileDialogOptions, TextEdit, Tx, col, el, row, text};
use rune_kit::{ButtonVariant, Callout, Checkbox, Kit, TextInput};
use std::path::PathBuf;

/// The current problem and the one button that helps most.
pub fn problem(app: &App, k: &Kit) -> Option<El> {
    let (failure, doing) = app.features.connection.setup.problem.as_ref()?;
    let Advice { title, words, fix } = advice(failure, *doing);
    let mut callout = Callout::danger().wrap_anywhere().says(title, words);
    if let Some(fix) = fix {
        callout = callout.child(row().key("problem-fix-row").child(ui::button(
            k,
            "problem-fix",
            fix.label(),
            ButtonVariant::Neutral,
            true,
            move |app, tx| match fix {
                Fix::PickProgram => pick_program(tx),
                Fix::CheckAgain => connect::check(app),
                Fix::UseAddress => connect::show(app, connect::Page::Address),
                Fix::JoinRunning => connect::join_running(app),
                Fix::RenewAccess => ask_renew(app),
            },
        )));
    }
    Some(callout.build(k).key("problem").role("alert"))
}

/// Why the app stopped trying to reach its server while its pages are still
/// open, for the banner above them.
pub fn stuck(app: &App, k: &Kit) -> Option<El> {
    let setup = &app.features.connection.setup;
    let (failure, doing) = setup.problem.as_ref()?;
    if app.live || setup.busy.is_some() || !matches!(doing, Doing::Connecting(_)) {
        return None;
    }
    let Advice { title, words, .. } = advice(failure, *doing);
    let actions = row()
        .key("stuck-again-row")
        .w_full()
        .flex_wrap()
        .gap(8.0)
        .child(
            ui::button(
                k,
                "stuck-again",
                "Reconnect",
                ButtonVariant::Neutral,
                true,
                |app, _| {
                    connect::reconnect(app);
                    app.after_notice("stale");
                },
            )
            .aside(),
        )
        .child(ui::button(
            k,
            "stuck-settings",
            "Connection settings",
            ButtonVariant::Ghost,
            app.route != Route::Settings(Section::Connection),
            |app, _| app.open_settings(Section::Connection),
        ));
    Some(
        Callout::warning()
            .wrap_anywhere()
            .says(
                format!("Not connected: {title}"),
                format!("{words} What you see may be out of date. What you’ve typed is kept."),
            )
            .child(actions.key("actions"))
            .build(k)
            .key("stale")
            .role("alert"),
    )
}

pub fn ask_renew(app: &mut App) {
    // The new tokens can't repeat what the old ones sent.
    let lost = app.unresolved.iter().any(|entry| {
        entry.item.authority != lil_rune_core::Authority::Owner
            && app
                .api
                .as_ref()
                .is_some_and(|api| api.repeatable(&entry.item))
    });
    let cost = if lost {
        " Unconfirmed actions sent with the old tokens can’t be retried after that."
    } else {
        ""
    };
    app.ask(Confirm {
        title: "Renew this app’s access?".into(),
        body: format!("The app gets new tokens from its server and reconnects. What you’ve typed is kept. Work on the server isn’t affected.{cost}"),
        action: "Renew access".into(),
        danger: false,
        run: Box::new(connect::renew),
    });
}

/// Ask for a file, then hand over its path.
pub fn pick(tx: &mut Tx, title: String, done: impl FnOnce(&mut App, PathBuf) + 'static) {
    let options = FileDialogOptions {
        title,
        ..FileDialogOptions::new().add_to_recent(false)
    };
    tx.open_file(options, move |app: &mut App, answer, _| match answer {
        Ok(Some(path)) => done(app, path),
        Ok(None) => {}
        Err(_) => app.notify("Couldn’t open the file picker. Type the path instead."),
    });
}

pub fn pick_program(tx: &mut Tx) {
    pick(tx, "Choose the lil-code program".into(), |app, path| {
        connect::pick_program(app, Some(path));
    });
}

/// A one-line field that fills its row.
pub fn input(
    k: &Kit,
    key: &str,
    label: &str,
    hint: &str,
    edit: &TextEdit,
    field: impl for<'a> Fn(&'a mut App) -> &'a mut TextEdit + 'static,
) -> El {
    TextInput::new(edit)
        .label(label.to_owned())
        .placeholder(hint.to_owned())
        .width(None)
        .spellcheck(false)
        .on_edit(field)
        .build(k)
        .key(key.to_owned())
}

/// A choice with a line explaining it.
pub fn check(
    k: &Kit,
    key: &str,
    on: bool,
    label: &str,
    detail: &str,
    toggle: impl Fn(&mut App) + 'static,
) -> El {
    let words = col()
        .gap(2.0)
        .a11y_hidden()
        .child(text(label.to_owned()).font(k.ty.ui).color(k.c.text_base))
        .child(ui::note(k, detail));
    Checkbox::new(on)
        .label(label)
        .description(detail)
        .content(words)
        .wrap_anywhere()
        .on_toggle(toggle)
        .build(k)
        .key(key.to_owned())
}

/// A state in words, with a dot for quick scanning.
pub fn state(k: &Kit, color: Color, words: &str) -> El {
    row()
        .gap(8.0)
        .center_y()
        .role("status")
        .label(words.to_owned())
        .child(el().size(8.0, 8.0).radius(4.0).fill(color))
        .child(
            text(words.to_owned())
                .font(k.ty.ui)
                .color(k.c.text_base)
                .shrink()
                .min_w(0.0)
                .wrap_anywhere(),
        )
}

/// An ID or address. These have no spaces, so they break anywhere.
pub fn mono(k: &Kit, words: &str) -> El {
    text(words.to_owned())
        .font(k.ty.mono)
        .color(k.c.text_base)
        .w_full()
        .wrap_anywhere()
        .selectable(true)
}

pub fn title(k: &Kit, words: &str) -> El {
    text(words.to_owned())
        .font(k.ty.ui_medium)
        .color(k.c.text_base)
}

/// What each permission lets a client do. Unknown ones stay visible.
pub fn scope(name: &str) -> (&str, &'static str) {
    match name {
        "discover" => ("Discover", "Check its own access and list methods"),
        "read" => ("Read", "See conversations, projects and results"),
        "organize" => ("Organize", "Rename, pin and archive conversations"),
        "run" => (
            "Run",
            "Start and stop turns, upload files and answer questions",
        ),
        "approve" => ("Approve", "Allow or deny what an agent asks to do"),
        "fileRead" => ("Read files", "List, search and open files in the project"),
        "fileWrite" => ("Edit files", "Replace files in the project"),
        "git" => ("Git", "Commit, change branches and restore files"),
        "mcp" => ("Tools", "Call every approved tool in the project"),
        "extension" => ("Extensions", "Read approved skills and plugin details"),
        "terminal" => (
            "Terminal",
            "Run any command as you, even outside the project",
        ),
        "admin" => ("Owner", "Do everything, including managing access"),
        other => (other, "This app doesn’t know this permission"),
    }
}
