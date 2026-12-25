//! Plain words for the failures this panel can explain better than a code.

use crate::ui;
use crate::ui::Says as _;
use lil_rune_core::Failure;
use rune::{El, col, text};
use rune_kit::{Callout, Kit};

/// The server leaves these out of a checkout's status without a flag.
pub(super) const PRIVATE: &str = "Files with private names, such as .env or anything in a folder called auth, are never listed here. Check those in a terminal.";
/// The same for one turn. The server doesn't say when it left one out.
pub(super) const UNLISTED: &str = "Files that Git ignores or that have private names, such as .env, may have changed without being listed.";

/// A title and what to do next, for the codes worth explaining here.
pub(super) fn explain(failure: &Failure) -> Option<(&'static str, &'static str)> {
    Some(match failure.code()? {
        "stale_git_state" => (
            "The checkout changed",
            "Something edited it after this was loaded, so nothing was done. Review the latest state, then try again.",
        ),
        "git_blocked" => (
            "Git isn’t ready",
            "Finish the merge, rebase or conflict in a terminal, then refresh.",
        ),
        "review_required" => (
            "Nothing complete to review",
            "The staged changes are empty or too large to show in full. Adjust what’s staged, then try again.",
        ),
        "branch_exists" => (
            "That branch exists",
            "Choose another name, or switch to it.",
        ),
        "unborn_branch" => (
            "No commits yet",
            "Make the first commit before creating or switching branches.",
        ),
        "dirty_checkout" => (
            "Commit your changes first",
            "Switching could overwrite edits, so the checkout must be clean. Nothing was changed. If nothing is listed, a file with a private name, such as .env, has changes. Check in a terminal.",
        ),
        "switch_failed" => (
            "Couldn’t switch branch",
            "Git refused. The branch may be checked out in another worktree. Nothing was changed.",
        ),
        "busy" => (
            "This checkout is in use",
            "An agent or terminal is still running here. Let it finish or stop it, then try again.",
        ),
        "not_git" => (
            "Not a Git repository",
            "This project’s folder isn’t the top of a Git repository. If it’s inside one, add that repository’s top folder as the project. Otherwise run “git init” there.",
        ),
        "untrusted" => (
            "This project isn’t trusted",
            "Trust the project in Settings before using its files.",
        ),
        "checkout_unavailable" => (
            "The checkout isn’t available",
            "Its folder may have been moved, or its worktree removed.",
        ),
        "git_unavailable" => (
            "Git didn’t work here",
            "Check that Git is installed on this computer. A checkout with thousands of changed files, or one that takes too long to read, needs a terminal instead.",
        ),
        "unsupported_git_config" => (
            "This repository isn’t supported",
            "Its Git settings would run other programs or use a layout the server avoids. Use a terminal instead.",
        ),
        "stale_state" => (
            "The checkout changed",
            "The file, what’s staged or the current commit isn’t what was reviewed, so nothing was done.",
        ),
        "restore_unavailable" => (
            "Can’t restore this",
            "There’s no complete saved copy from before this turn.",
        ),
        "worktree_changed" => (
            "The worktree changed",
            "It has edits, new commits or other files that removing it would lose. Nothing was removed.",
        ),
        "worktree_unavailable" => (
            "The worktree can’t be checked",
            "Its folder is missing or has been moved. Nothing was removed.",
        ),
        "github_disabled" => (
            "GitHub isn’t set up",
            "Stop the server, open Server options where you connect, choose the GitHub CLI, turn on “Let agents use the network”, then start it again.",
        ),
        "github_unavailable" => (
            "Can’t read from GitHub",
            "Run “gh auth status” in a terminal to check you’re signed in and online, and that you can open this repository.",
        ),
        "repository_mismatch" => (
            "That’s a different repository",
            "It isn’t the GitHub repository this checkout uses as its origin.",
        ),
        "stale_head" => (
            "GitHub has a different commit",
            "Push this branch in a terminal, or pull the newer commits, then refresh. Nothing was published.",
        ),
        "not_found" => (
            "Not found",
            "It may have been removed. Refresh to see what’s there now.",
        ),
        _ => return None,
    })
}

/// The explanation, or the shared one for anything unfamiliar.
pub(super) fn trouble(k: &Kit, failure: &Failure) -> El {
    match explain(failure) {
        Some((title, next)) => Callout::warning()
            .wrap_anywhere()
            .says(title, next)
            .build(k)
            .role("alert"),
        None => ui::folder_failure(k, failure),
    }
    .key("trouble")
}

/// A centered message with something to press.
pub(super) fn message(k: &Kit, title: &str, detail: &str, action: El) -> El {
    col()
        .w_full()
        .h_full()
        .center()
        .gap(10.0)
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
                .wrap_anywhere(),
        )
        .child(action)
}

/// A path, branch or other name from a repository or GitHub, on one line with
/// nothing hidden. Only ever for reading. What's sent keeps the original.
pub(super) fn name(words: &str) -> String {
    ui::visible(words)
        .replace('\n', "\\u{A}")
        .replace('\t', "\\u{9}")
}

/// Warns that words about to be sent hold characters a text field can't show,
/// and spells out the first place they appear.
pub(super) fn hidden(k: &Kit, what: &str, words: &str) -> Option<El> {
    // Windows line endings come along with pasted text and do no harm.
    let words = words.replace("\r\n", "\n");
    let line = words
        .lines()
        .find(|line| name(line) != line.replace('\t', "\\u{9}"))?;
    let shown = ui::visible(line);
    let same = line.chars().zip(shown.chars()).take_while(|(a, b)| a == b);
    let at = same.count();
    let around: String = shown
        .chars()
        .skip(at.saturating_sub(40))
        .take(120)
        .collect();
    Some(
        Callout::warning()
            .wrap_anywhere()
            .says(
                format!("{what} has hidden characters"),
                "They’ll be sent as they are. Spelled out, it reads:",
            )
            .child(
                text(around)
                    .font(k.ty.mono)
                    .color(k.c.text_base)
                    .w_full()
                    .wrap_anywhere(),
            )
            .build(k)
            .role("alert"),
    )
}

/// The first line, short enough for a menu, with nothing hidden.
pub(super) fn brief(words: &str, limit: usize) -> String {
    let mut lines = words.lines().filter(|line| !line.trim().is_empty());
    let line = name(lines.next().unwrap_or_default().trim());
    let mut short: String = line.chars().take(limit).collect();
    if short.len() < line.len() || lines.next().is_some() {
        short.truncate(short.trim_end().len());
        short.push('…');
    }
    short
}

pub(super) fn sha(commit: &str) -> String {
    name(&commit.chars().take(7).collect::<String>())
}

pub(super) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
