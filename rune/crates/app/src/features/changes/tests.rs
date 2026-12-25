//! Real repositories, a real server and real presses. Git runs with no
//! personal configuration, and pull requests go to a small stand-in for `gh`.

use super::{METHODS, View};
use crate::{App, Hint, Pane, testing::Ui};
use lil_rune_core::{
    Api, Authority, Prepared, connect_direct, model,
    protocol::{
        Access, Bind, Location, Register, StartThread,
        methods::{self, Method},
    },
    testing::{LossyProxy, Managed, Server},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use zeroize::Zeroizing;

const NAME: &str = "Avery Example";
const EMAIL: &str = "avery@example.invalid";

fn git(root: &Path, args: &[&str]) -> String {
    let (ok, out) = try_git(root, args);
    assert!(ok, "git {args:?}: {out}");
    out
}

fn try_git(root: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("/usr/bin/git")
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let error = String::from_utf8_lossy(&out.stderr);
    (
        out.status.success(),
        if text.is_empty() { error.into() } else { text },
    )
}

fn id() -> String {
    lil_rune_core::fresh_id()
}

fn root(ui: &Ui, name: &str) -> PathBuf {
    ui.server.dir.path().canonicalize().unwrap().join(name)
}

/// Do what the sidebar does: put the server's lists where every panel looks.
fn sync(ui: &mut Ui) {
    let threads = ui.call("thread.list", json!({"includeArchived": true}));
    let projects = ui.call("project.list", json!({}));
    let threads: model::Threads = model::read(&threads).unwrap();
    let projects: lil_rune_core::protocol::Projects = model::read(&projects).unwrap();
    ui.act(move |app| {
        app.shared.threads = threads.threads;
        app.shared.projects = projects.projects;
    });
}

fn show(ui: &mut Ui, thread: &str) {
    sync(ui);
    let id = thread.to_owned();
    ui.act(move |app| {
        app.open_thread(id);
        app.show_pane(Pane::Changes);
    });
}

/// Pick a view by whichever control the panel's width gives.
fn view(ui: &mut Ui, view: View) {
    ui.act(move |app| {
        app.features.changes.view = view;
        app.show_pane(Pane::Changes);
    });
}

fn wait_for(ui: &Ui, thread: &str, status: &str) -> Value {
    let start = Instant::now();
    loop {
        let snapshot = ui.call("thread.read", json!({"threadId": thread}));
        let now = snapshot["thread"]["status"].as_str().unwrap();
        let items = snapshot["items"].as_array().unwrap();
        let turn = &snapshot["thread"]["turnId"];
        // The fake agent says this only once the baseline is saved.
        let ready = status != "running"
            || items.iter().any(|item| {
                item["turnId"] == *turn && item["role"] == "assistant" && item["text"] == "waiting"
            });
        if now == status && ready {
            return snapshot;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{status}: {snapshot}"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn start(ui: &Ui, project: &str, location: Value) -> (String, PathBuf) {
    let made = ui.call(
        "thread.start",
        json!({"requestId": id(), "projectId": project, "agent": "fake", "access": "edit",
               "prompt": "wait", "location": location}),
    );
    let thread = made["threadId"].as_str().unwrap().to_owned();
    let snapshot = wait_for(ui, &thread, "running");
    let path = snapshot["thread"]["path"].as_str().unwrap().into();
    (thread, path)
}

fn finish(ui: &Ui, thread: &str) {
    let now = ui.call("thread.read", json!({"threadId": thread}));
    let turn = &now["thread"]["turnId"];
    ui.call(
        "turn.cancel",
        json!({"requestId": id(), "threadId": thread, "turnId": turn}),
    );
    wait_for(ui, thread, "cancelled");
}

fn local() -> Value {
    json!({"kind": "local"})
}

/// A finished conversation whose one turn made these edits.
fn edited(ui: &Ui, project: &str, edits: impl Fn(&Path)) -> String {
    let (thread, path) = start(ui, project, local());
    edits(&path);
    finish(ui, &thread);
    thread
}

fn has(ui: &mut Ui, words: &str) -> bool {
    ui.tree().contains(words)
}

#[track_caller]
fn until_text(ui: &mut Ui, words: &str) {
    let start = Instant::now();
    while !has(ui, words) {
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "timed out waiting for “{words}”\n{}",
            ui.tree()
        );
        std::thread::sleep(Duration::from_millis(10));
        ui.settle();
    }
}

fn enabled(ui: &mut Ui, role: &str, name: &str) -> bool {
    let tree: Value = serde_json::from_str(&ui.tree()).unwrap();
    fn find(node: &Value, role: &str, name: &str) -> Option<bool> {
        if let Some(map) = node.as_object() {
            let is = |key: &str, want: &str| {
                map.get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.eq_ignore_ascii_case(want))
            };
            if is("role", role) && (is("name", name) || is("label", name)) {
                let states = map.get("states").and_then(Value::as_array);
                return Some(!states.is_some_and(|all| all.iter().any(|s| s == "disabled")));
            }
            return map.values().find_map(|v| find(v, role, name));
        }
        node.as_array()?.iter().find_map(|v| find(v, role, name))
    }
    find(&tree, role, name).unwrap_or_else(|| panic!("no {role} “{name}”"))
}

/// Wait until a button can be pressed, then press it.
#[track_caller]
fn press(ui: &mut Ui, name: &str) {
    let start = Instant::now();
    while !ui.shows("button", name) || !enabled(ui, "button", name) {
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "“{name}” never became available\n{}",
            ui.tree()
        );
        std::thread::sleep(Duration::from_millis(10));
        ui.settle();
    }
    ui.press("button", name);
}

/// Wait until the checkout can be acted on.
fn ready(ui: &mut Ui) {
    ui.until("the checkout", |app| app.features.changes.tree.ready());
}

/// Wait until nothing on screen says it's still being read.
fn loaded(ui: &mut Ui) {
    let start = Instant::now();
    loop {
        ui.settle();
        let tree = ui.tree();
        if !["Loading", "Reading", "Checking", "Asking"]
            .iter()
            .any(|word| tree.contains(word))
        {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "still loading\n{tree}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Every button keeps clear of the window's right edge. `audit` allows touching it.
fn clear_of_the_edge(ui: &mut Ui, window: f64) {
    fn check(node: &serde_json::Value, window: f64) {
        if node["role"] == "button" {
            let at = |index: usize| node["bounds"][index].as_f64().unwrap();
            let right = at(0) + at(2);
            assert!(right <= window - 4.0, "{} ends at {right}", node["name"]);
        }
        for child in node["children"].as_array().into_iter().flatten() {
            check(child, window);
        }
    }
    let tree: serde_json::Value = serde_json::from_str(&ui.tree()).unwrap();
    assert!(tree.to_string().contains("\"button\""));
    check(&tree, window);
}

/// Press a copy button with a clipboard of the test's own.
fn copy(ui: &mut Ui, name: &str) -> String {
    let clipboard = rune::clipboard::memory();
    ui.rt().use_clipboard(&clipboard);
    press(ui, name);
    clipboard
        .text()
        .map(|text| text.to_string())
        .unwrap_or_default()
}

/// The app through a proxy that can swallow replies.
fn lossy(server: Server) -> (Ui, LossyProxy, tokio::runtime::Runtime) {
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    (ui, proxy, net)
}

fn attempted(app: &App, method: &str) -> usize {
    let log = app.api.as_ref().unwrap().log();
    log.iter().filter(|call| call.method == method).count()
}

#[test]
fn every_method_belongs_to_this_panel() {
    assert_eq!(METHODS.len(), 15);
}

#[test]
fn one_turns_changes_stay_apart_from_edits_around_it() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    fs::write(repo.join("README.md"), "# Sample\n\nMine first.\n").unwrap();
    fs::write(repo.join("old.txt"), "going away\n").unwrap();
    git(&repo, &["add", "old.txt"]);
    git(&repo, &["commit", "-qm", "Old"]);
    let thread = edited(&ui, &project, |at| {
        fs::write(
            at.join("README.md"),
            "# Sample\n\nMine first.\nThe turn’s.\n",
        )
        .unwrap();
        fs::write(
            at.join("src/main.rs"),
            "fn main() {\n    println!(\"hello there\");\n}\n",
        )
        .unwrap();
        fs::write(
            at.join("src/a_new_module_with_a_long_name.rs"),
            "pub fn new() {}\n",
        )
        .unwrap();
        fs::write(at.join("logo.bin"), b"\0\x01binary").unwrap();
        fs::remove_file(at.join("old.txt")).unwrap();
    });
    // Mine, after the turn finished.
    fs::write(repo.join("later.txt"), "not the turn’s\n").unwrap();
    show(&mut ui, &thread);
    ui.until_shown("button", "src/main.rs, modified, 1 added, 1 removed");
    assert!(ui.sent("changes.diff"));
    assert!(ui.shows("button", "old.txt, deleted, 0 added, 1 removed"));
    assert!(has(&mut ui, "edited before this turn"));
    assert!(has(&mut ui, "Later edits aren’t included"));
    assert!(!has(&mut ui, "later.txt"));
    assert!(has(&mut ui, "logo.bin"));
    ui.audit();
    ui.snap("changes-conversation");

    assert_eq!(copy(&mut ui, "Copy path src/main.rs"), "src/main.rs");
    // Folding the list leaves the diff.
    let summary = "5 files, 3 added, 2 removed";
    press(&mut ui, summary);
    assert!(!ui.shows("button", "src/main.rs, modified, 1 added, 1 removed"));
    press(&mut ui, summary);

    // A second turn that changes nothing says so, and the first is still there.
    ui.call(
        "turn.start",
        json!({"requestId": id(), "threadId": thread, "prompt": "just talk"}),
    );
    wait_for(&ui, &thread, "completed");
    sync(&mut ui);
    until_text(&mut ui, "No listed file changed during this turn.");
    ui.press("combobox", "Turn");
    ui.snap("changes-turns");
    ui.press("option", "Turn 1 · wait");
    ui.until_shown("button", "src/main.rs, modified, 1 added, 1 removed");
}

#[test]
fn a_running_turn_and_an_unknown_status_never_look_finished() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let (thread, _) = start(&ui, &project, local());
    show(&mut ui, &thread);
    until_text(&mut ui, "Still working");
    assert_eq!(attempted(ui.app(), "changes.diff"), 0);
    ui.audit();
    ui.until("the turns", |app| app.features.changes.turns.idle());
    ui.act(|app| {
        app.features.changes.turns.pretend_unknown("hibernating");
    });
    assert!(has(&mut ui, "Status not recognized") && has(&mut ui, "Unknown (hibernating)"));
    assert!(!has(&mut ui, "didn’t change any files"));
    finish(&ui, &thread);
    sync(&mut ui);
    until_text(&mut ui, "No listed file changed during this turn.");
}

#[test]
fn restoring_undoes_one_file_after_showing_exactly_what_changes() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let before = fs::read_to_string(repo.join("src/main.rs")).unwrap();
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(at.join("extra.txt"), "extra\n").unwrap();
        fs::remove_file(at.join("README.md")).unwrap();
    });
    show(&mut ui, &thread);

    press(&mut ui, "Restore src/main.rs");
    until_text(
        &mut ui,
        "Puts src/main.rs back to how it was before this turn.",
    );
    ui.audit();
    ui.snap("changes-restore");
    press(&mut ui, "Restore file…");
    // Changing your mind leaves the file alone.
    press(&mut ui, "Cancel");
    assert_eq!(attempted(ui.app(), "changes.restore"), 0);
    press(&mut ui, "Restore file…");
    ui.snap("changes-restore-confirm");
    press(&mut ui, "Restore file");
    ui.until("the restore", |app| {
        app.features.changes.turns.restore.is_none()
    });
    assert!(ui.sent("changes.preview") && ui.sent("changes.restore"));
    assert_eq!(
        fs::read_to_string(repo.join("src/main.rs")).unwrap(),
        before
    );
    assert!(repo.join("extra.txt").exists(), "one file at a time");

    press(&mut ui, "Restore extra.txt");
    until_text(&mut ui, "Deletes extra.txt, which this turn created.");
    press(&mut ui, "Delete file…");
    press(&mut ui, "Delete file");
    ui.until("the removal", |app| {
        app.features.changes.turns.restore.is_none()
    });
    assert!(!repo.join("extra.txt").exists());

    press(&mut ui, "Restore README.md");
    until_text(&mut ui, "Brings back README.md, which this turn deleted.");
    press(&mut ui, "Restore file…");
    press(&mut ui, "Restore file");
    ui.until("the return", |app| {
        app.features.changes.turns.restore.is_none()
    });
    assert!(repo.join("README.md").exists());
}

#[test]
fn an_edit_between_preview_and_restore_wins() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let file = root(&ui, "sample").join("src/main.rs");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("src/main.rs"), "fn main() {}\n").unwrap();
    });
    show(&mut ui, &thread);
    press(&mut ui, "Restore src/main.rs");
    press(&mut ui, "Restore file…");
    fs::write(&file, "fn main() { mine() }\n").unwrap();
    press(&mut ui, "Restore file");
    until_text(&mut ui, "The checkout changed");
    ui.snap("changes-restore-stale");
    ui.audit();
    assert_eq!(fs::read_to_string(&file).unwrap(), "fn main() { mine() }\n");
    assert!(ui.app().unresolved.is_empty());
    assert!(!enabled(&mut ui, "button", "Restore file…"));
}

#[test]
fn a_lost_restore_is_compared_before_anything_is_offered() {
    let (mut ui, proxy, _net) = lossy(Server::start());
    let project = ui.project("sample");
    let file = root(&ui, "sample").join("src/main.rs");
    let before = fs::read_to_string(&file).unwrap();
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("src/main.rs"), "fn main() {}\n").unwrap();
    });
    show(&mut ui, &thread);
    press(&mut ui, "Restore src/main.rs");
    press(&mut ui, "Restore file…");
    proxy.lose_replies(true);
    press(&mut ui, "Restore file");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    assert!(!enabled(&mut ui, "button", "Restore file…"));
    ui.until("the connection", |app| app.live);
    press(&mut ui, "Preview again");
    until_text(&mut ui, "The checkout is different now");
    // Looking once more must not take the restored file for an untouched one.
    press(&mut ui, "Preview again");
    ui.until("the second look", |app| {
        let page = app.features.changes.turns.restore.as_ref();
        page.is_some_and(|page| !page.busy())
    });
    until_text(&mut ui, "The checkout is different now");
    ui.audit();
    ui.snap("changes-restore-lost");
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert_eq!(attempted(ui.app(), "changes.restore"), 1);
    let checked = ui.rt().find_all_by_role("button", "I checked it").len();
    assert!(checked >= 1);
}

#[test]
fn files_are_staged_reviewed_and_committed() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "# Sample\n\nBetter.\n").unwrap();
    fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(repo.join("notes.txt"), "notes\n").unwrap();
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Stage README.md");
    ui.until_shown("button", "Unstage README.md");
    assert_eq!(
        git(&repo, &["diff", "--cached", "--name-only"]),
        "README.md"
    );
    ui.until_shown("button", "Review and commit");
    ready(&mut ui);
    ui.audit();
    ui.snap("changes-tree");

    press(&mut ui, "Stage all in untracked");
    ui.until_shown("button", "Unstage notes.txt");
    press(&mut ui, "Unstage all in staged");
    ui.until_shown("button", "Stage notes.txt");
    assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]), "");
    press(&mut ui, "Stage README.md");
    ui.until_shown("button", "Unstage README.md");

    press(&mut ui, "Review and commit");
    until_text(&mut ui, "Write a commit message.");
    assert!(!enabled(&mut ui, "button", "Commit to main"));
    ui.fill("Commit message", "Improve the readme\n\nIt was thin.");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ui.audit();
    ui.snap("changes-commit");
    press(&mut ui, "Commit to main");
    ui.until("the commit", |app| {
        app.features.changes.tree.review.is_none()
    });
    for method in ["git.status", "git.stage", "git.unstage", "git.commit"] {
        assert!(ui.sent(method), "{method}");
    }
    assert_eq!(
        git(&repo, &["log", "-1", "--format=%an <%ae>%n%B"]),
        format!("{NAME} <{EMAIL}>\nImprove the readme\n\nIt was thin.")
    );
    assert_eq!(
        git(&repo, &["show", "--name-only", "--format=", "HEAD"]),
        "README.md"
    );
    ui.until("the new state", |app| app.features.changes.tree.ready());
    assert!(ui.shows("button", "Stage notes.txt"));
    assert!(!ui.shows("button", "Unstage README.md"));

    // The author is remembered, privately. The message isn't reused.
    let saved = ui.server.dir.path().join("app/changes.json");
    let start = Instant::now();
    while !saved.exists() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(fs::read_to_string(&saved).unwrap().contains(EMAIL));
    assert_eq!(
        fs::metadata(&saved).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(ui.app().features.changes.tree.draft.message.text.is_empty());
}

#[test]
fn an_outside_edit_stops_staging_and_committing_and_keeps_the_message() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "one\n").unwrap();
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ui.until_shown("button", "Stage README.md");
    fs::write(repo.join("README.md"), "two, unseen\n").unwrap();
    press(&mut ui, "Stage README.md");
    until_text(&mut ui, "The checkout changed");
    ready(&mut ui);
    ui.snap("changes-stale");
    assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]), "");
    // The panel has caught up, so the same press now works.
    press(&mut ui, "Stage README.md");
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "Keep these words");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("sneaky.txt"), "staged elsewhere\n").unwrap();
    git(&repo, &["add", "sneaky.txt"]);
    press(&mut ui, "Commit to main");
    until_text(&mut ui, "so nothing was committed");
    ui.audit();
    ui.snap("changes-commit-stale");
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head);
    assert!(!enabled(&mut ui, "button", "Commit to main"));
    assert_eq!(
        ui.app().features.changes.tree.draft.message.text,
        "Keep these words"
    );
    assert!(ui.app().unresolved.is_empty());
    press(&mut ui, "Show latest");
    until_text(&mut ui, "sneaky.txt");
    press(&mut ui, "Commit to main");
    ui.until("the commit", |app| {
        app.features.changes.tree.review.is_none()
    });
    assert_eq!(
        git(&repo, &["show", "--name-only", "--format=", "HEAD"]),
        "README.md\nsneaky.txt"
    );
}

#[test]
fn a_lost_commit_is_found_in_the_checkout_and_not_made_twice() {
    let (mut ui, proxy, _net) = lossy(Server::start());
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "one\n").unwrap();
    git(&repo, &["add", "README.md"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "Only once");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ui.until("the patch", |app| {
        app.features
            .changes
            .tree
            .review
            .as_ref()
            .is_some_and(|r| !r.busy())
    });
    proxy.lose_replies(true);
    press(&mut ui, "Commit to main");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    // Reconnecting reads the checkout again by itself.
    until_text(&mut ui, "It looks done");
    ui.snap("changes-commit-lost");
    assert!(!enabled(&mut ui, "button", "Commit to main"));
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]), "2");
    assert_eq!(attempted(ui.app(), "git.commit"), 1);
    assert_eq!(
        ui.app().features.changes.tree.draft.message.text,
        "Only once",
        "an uncertain commit keeps its message"
    );
}

#[test]
fn branches_are_created_and_switched_without_losing_edits() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    until_text(&mut ui, "No changes");
    press(&mut ui, "New branch");
    ui.fill("New branch name", "bad..name");
    until_text(&mut ui, "Git doesn’t allow that name.");
    assert!(!enabled(&mut ui, "button", "Create"));
    press(&mut ui, "Cancel");
    press(&mut ui, "New branch");
    ui.fill("New branch name", "feature/one");
    ready(&mut ui);
    ui.audit();
    ui.snap("changes-branch-new");
    press(&mut ui, "Create");
    ui.until("the branch", |app| {
        app.notices
            .iter()
            .any(|n| n.text.contains("Created feature/one"))
    });
    assert_eq!(git(&repo, &["branch", "--show-current"]), "main");

    let choose = |ui: &mut Ui, name: &str| {
        ui.until("the checkout", |app| app.features.changes.tree.ready());
        ui.press("combobox", "Branch");
        ui.press("option", name);
    };
    ui.until("the list", |app| {
        app.features.changes.tree.ready() && app.features.changes.tree.knows("feature/one")
    });
    ui.press("combobox", "Branch");
    ui.snap("changes-branches");
    ui.press("option", "feature/one");
    ui.until("the switch", |app| {
        app.notices
            .iter()
            .any(|n| n.text == "Switched to feature/one")
    });
    assert_eq!(git(&repo, &["branch", "--show-current"]), "feature/one");
    for method in ["git.branch.list", "git.branch.create", "git.branch.switch"] {
        assert!(ui.sent(method), "{method}");
    }

    // Edits would be at risk, so nothing moves.
    fs::write(repo.join("README.md"), "mine\n").unwrap();
    press(&mut ui, "Refresh");
    ui.until_shown("button", "Stage README.md");
    choose(&mut ui, "main");
    until_text(&mut ui, "Commit your changes first");
    assert_eq!(git(&repo, &["branch", "--show-current"]), "feature/one");
    assert_eq!(
        fs::read_to_string(repo.join("README.md")).unwrap(),
        "mine\n"
    );
}

#[test]
fn unusual_checkouts_say_what_they_are() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    until_text(&mut ui, "No changes");

    git(&repo, &["checkout", "-q", "--detach"]);
    press(&mut ui, "Refresh");
    until_text(&mut ui, "Not on a branch");
    until_text(&mut ui, "Detached at");
    ui.audit();
    ui.snap("changes-detached");
    git(&repo, &["checkout", "-q", "main"]);

    // A real conflict, made with Git.
    git(&repo, &["checkout", "-qb", "side"]);
    fs::write(repo.join("README.md"), "side\n").unwrap();
    git(&repo, &["commit", "-qam", "Side"]);
    git(&repo, &["checkout", "-q", "main"]);
    fs::write(repo.join("README.md"), "main\n").unwrap();
    git(&repo, &["commit", "-qam", "Main"]);
    assert!(!try_git(&repo, &["merge", "side"]).0);
    fs::write(repo.join("other.txt"), "other\n").unwrap();
    press(&mut ui, "Refresh");
    until_text(&mut ui, "Resolve the conflicts first");
    ui.until_shown("group", "README.md, conflicted");
    assert!(!enabled(&mut ui, "button", "Stage other.txt"));
    ui.audit();
    ui.snap("changes-conflicts");

    // A repository before its first commit.
    let new = root(&ui, "fresh");
    fs::create_dir(&new).unwrap();
    git(&new, &["init", "-q", "-b", "main"]);
    fs::write(new.join("first.txt"), "first\n").unwrap();
    let made = ui.call(
        "project.register",
        json!({"requestId": id(), "path": new, "name": "fresh", "trusted": true}),
    );
    let thread = edited(&ui, made["projectId"].as_str().unwrap(), |_| {});
    show(&mut ui, &thread);
    until_text(&mut ui, "no commits yet");
    assert!(!enabled(&mut ui, "button", "New branch"));
    ready(&mut ui);
    ui.snap("changes-unborn");
    press(&mut ui, "Stage first.txt");
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "First");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    press(&mut ui, "Commit to main");
    ui.until("the commit", |app| {
        app.features.changes.tree.review.is_none()
    });
    assert_eq!(git(&new, &["log", "--format=%s"]), "First");

    // A folder without Git.
    let plain = root(&ui, "plain");
    fs::create_dir(&plain).unwrap();
    let made = ui.call(
        "project.register",
        json!({"requestId": id(), "path": plain, "name": "plain", "trusted": true}),
    );
    let made = ui.call(
        "thread.start",
        json!({"requestId": id(), "projectId": made["projectId"], "agent": "fake",
               "access": "none", "prompt": "hello", "location": local()}),
    );
    let thread = made["threadId"].as_str().unwrap().to_owned();
    wait_for(&ui, &thread, "completed");
    show(&mut ui, &thread);
    until_text(&mut ui, "Not a Git repository");
    ui.act(|app| app.notices.clear());
    ui.audit();
    ui.snap("changes-no-git");
}

#[test]
fn conversations_without_a_checkout_here_explain_why() {
    let mut ui = Ui::start();
    let made = ui.call(
        "thread.start",
        json!({"requestId": id(), "projectId": null, "agent": "fake", "access": "none",
               "prompt": "hello", "location": local()}),
    );
    let thread = made["threadId"].as_str().unwrap().to_owned();
    wait_for(&ui, &thread, "completed");
    show(&mut ui, &thread);
    until_text(&mut ui, "No changes to compare");
    for each in [View::Tree, View::Worktrees, View::Pulls] {
        view(&mut ui, each);
        until_text(&mut ui, "No project");
        ui.audit();
    }
    ui.snap("changes-no-project");
    assert_eq!(attempted(ui.app(), "git.status"), 0);

    let project = ui.project("sample");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("README.md"), "changed\n").unwrap();
    });
    show(&mut ui, &thread);
    // A second computer can't be had here, so only the owner's ID is changed.
    ui.hold();
    ui.act(|app| {
        for thread in &mut app.shared.threads {
            thread.owner_id = "another-computer".into();
        }
    });
    view(&mut ui, View::Tree);
    until_text(&mut ui, "On another computer");
    ui.snap("changes-remote");
    view(&mut ui, View::Conversation);
    ui.until_shown("button", "Copy path README.md");
    assert!(!ui.shows("button", "Restore README.md"));
}

#[test]
fn a_narrow_token_sees_only_what_it_may_use() {
    let mut ids = String::new();
    let server = Server::start();
    let tokio = tokio::runtime::Runtime::new().unwrap();
    let project = tokio.block_on(server.project("sample"));
    ids.push_str(&project);
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { server.scoped(&["read"], Some(&ids)).await })
    });
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("README.md"), "changed\n").unwrap();
    });
    show(&mut ui, &thread);
    ui.until_shown("button", "Copy path README.md");
    assert!(!ui.shows("button", "Restore README.md"));
    for each in [View::Tree, View::Worktrees, View::Pulls] {
        view(&mut ui, each);
        until_text(&mut ui, "Not permitted");
        ui.audit();
    }
    for method in [
        "git.status",
        "worktree.list",
        "pull.list",
        "changes.preview",
    ] {
        assert_eq!(attempted(ui.app(), method), 0, "{method}");
    }
}

#[test]
fn a_git_token_can_stage_but_not_publish() {
    let server = Server::start();
    let tokio = tokio::runtime::Runtime::new().unwrap();
    let project = tokio.block_on(server.project("sample"));
    let scope = project.clone();
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { server.scoped(&["read", "git"], Some(&scope)).await })
    });
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("README.md"), "changed\n").unwrap();
    });
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Stage README.md");
    ui.until_shown("button", "Unstage README.md");
    assert!(ui.sent("git.stage"));
    view(&mut ui, View::Worktrees);
    until_text(&mut ui, "No worktrees");
    view(&mut ui, View::Pulls);
    until_text(&mut ui, "Not permitted");
    assert_eq!(attempted(ui.app(), "pull.list"), 0);
}

#[test]
fn only_clean_worktrees_can_be_removed_and_only_after_a_fresh_look() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let tree = || json!({"kind": "newWorktree", "base": "HEAD"});
    let (clean, clean_at) = start(&ui, &project, tree());
    finish(&ui, &clean);
    let (dirty, dirty_at) = start(&ui, &project, tree());
    fs::write(dirty_at.join("README.md"), "work in progress\n").unwrap();
    finish(&ui, &dirty);
    let (busy, _) = start(&ui, &project, tree());
    show(&mut ui, &dirty);
    // Its own checkout, not the project's.
    view(&mut ui, View::Tree);
    ui.until_shown("button", "Stage README.md");

    let remove = format!("Remove the worktree of wait ({})", &clean[..8]);
    view(&mut ui, View::Worktrees);
    until_text(&mut ui, "Has changes");
    assert!(has(&mut ui, "In use") && has(&mut ui, "It’s safe to remove."));
    assert_eq!(ui.rt().find_all_by_role("button", &remove).len(), 1);
    ui.audit();
    ui.snap("changes-worktrees");

    // Edited since the list loaded: the fresh look stops it.
    fs::write(clean_at.join("new.txt"), "new\n").unwrap();
    press(&mut ui, &remove);
    ui.until("the refusal", |app| {
        app.notices
            .iter()
            .any(|n| n.text.contains("Nothing was removed"))
    });
    assert!(ui.app().confirm.is_none() && clean_at.exists());
    fs::remove_file(clean_at.join("new.txt")).unwrap();

    // Edited while the question is open: the server stops it.
    press(&mut ui, "Refresh");
    press(&mut ui, &remove);
    ui.until("the question", |app| app.confirm.is_some());
    ui.snap("changes-worktree-confirm");
    fs::write(clean_at.join("new.txt"), "new\n").unwrap();
    press(&mut ui, "Remove worktree");
    ui.until("the answer", |app| attempted(app, "worktree.remove") == 1);
    until_text(
        &mut ui,
        "It has edits, new commits or other files that removing it would lose.",
    );
    assert!(clean_at.join("new.txt").exists());
    assert!(ui.app().unresolved.is_empty());
    fs::remove_file(clean_at.join("new.txt")).unwrap();

    press(&mut ui, "Refresh");
    press(&mut ui, &remove);
    ui.until("the question", |app| app.confirm.is_some());
    press(&mut ui, "Remove worktree");
    ui.until("the removal", |app| {
        app.notices.iter().any(|n| n.text == "Worktree removed")
    });
    assert!(ui.sent("worktree.list") && ui.sent("worktree.remove"));
    assert!(!clean_at.exists() && dirty_at.exists());
    finish(&ui, &busy);
}

#[test]
fn a_lost_removal_is_checked_against_the_list() {
    let (mut ui, proxy, _net) = lossy(Server::start());
    let project = ui.project("sample");
    let (thread, at) = start(
        &ui,
        &project,
        json!({"kind": "newWorktree", "base": "HEAD"}),
    );
    finish(&ui, &thread);
    show(&mut ui, &thread);
    view(&mut ui, View::Worktrees);
    press(&mut ui, "Remove the worktree of wait");
    ui.until("the question", |app| app.confirm.is_some());
    proxy.lose_replies(true);
    press(&mut ui, "Remove worktree");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    until_text(&mut ui, "It isn’t listed any more");
    ui.snap("changes-worktree-lost");
    assert!(!at.exists());
    assert_eq!(attempted(ui.app(), "worktree.remove"), 1);
}

#[test]
fn unsent_words_belong_to_their_own_checkout() {
    let mut ui = Ui::start();
    let (one, two) = (ui.project("one"), ui.project("two"));
    let first = edited(&ui, &one, |at| fs::write(at.join("a.txt"), "a\n").unwrap());
    let second = edited(&ui, &two, |_| {});
    git(&root(&ui, "one"), &["add", "a.txt"]);
    show(&mut ui, &first);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "For one");
    show(&mut ui, &second);
    until_text(&mut ui, "No changes");
    assert!(ui.app().features.changes.tree.draft.message.text.is_empty());
    show(&mut ui, &first);
    press(&mut ui, "Review and commit");
    until_text(&mut ui, "For one");
}

// Pull requests

/// Answers the server's fixed GraphQL queries from files beside it. `mode`
/// picks a failure. Nothing reaches the network.
const GH: &str = r#"#!/usr/bin/python3 -I
import json, sys
from pathlib import Path
root = Path(__file__).parent
request = json.load(sys.stdin)
q, v = request["query"], request["variables"]
mode = (root / "mode").read_text()
oid = (root / "head").read_text()
with (root / "log").open("a") as log:
    log.write(q.split("(")[0] + "\n")
if mode == "signed-out":
    print("To get started with GitHub CLI, run: gh auth login", file=sys.stderr)
    sys.exit(4)
repo = {"nameWithOwner": "example/sample", "id": "repo-id"}
made = root / "made"
def pull(number, title, head, draft, oid, body):
    return {"number": number, "state": "OPEN", "isDraft": draft, "title": title, "body": body,
            "baseRefName": "main", "headRefName": head, "headRefOid": oid,
            "repository": dict(repo), "headRepository": dict(repo)}
pulls = [pull(7, "Make the greeting friendlier for people who are new here", "greeting", False, oid,
              "Says hello properly.\n\n<script>not run</script>")]
if made.exists():
    saved = json.loads(made.read_text())
    pulls.insert(0, pull(8, saved["title"], saved["headRefName"], saved["draft"],
                         "2" * 40 if mode == "moved" else oid, saved.get("body") or ""))
if mode == "odd":
    pulls = [pull(7, "Looks \u202efine", "greet\u2066ing", False, oid, "Says \u202ehello.")]
if mode == "fork":
    pulls = [pull(9, "Something unrelated", "feature/one", False, "3" * 40, "Mine.")]
    pulls[0]["headRepository"] = {**repo, "nameWithOwner": "stranger/sample"}
def respond(data):
    print(json.dumps({"data": data}))
    sys.exit(0)
if q.startswith("query LilCodeList"):
    found = [p for p in pulls if v.get("head") in (None, p["headRefName"])]
    repo["pullRequests"] = {"totalCount": len(found), "nodes": found}
    respond({"repository": repo})
if q.startswith("query LilCodeRead"):
    pr = next(p for p in pulls if p["number"] == v["number"])
    checks = {"state": "PENDING", "contexts": {"totalCount": 2, "nodes": [
        {"__typename": "CheckRun", "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS"},
        {"__typename": "StatusContext", "context": "lint", "state": "PENDING"}]}}
    pr["commits"] = {"nodes": [{"commit": {"oid": pr["headRefOid"], "statusCheckRollup": checks}}]}
    pr["reviewThreads"] = {"totalCount": 1, "nodes": [{"path": "src/main.rs", "line": 2,
        "isResolved": False, "isOutdated": False,
        "comments": {"totalCount": 3, "nodes": [{"author": {"login": "reviewer"}, "body": "Needs a test."}]}}]}
    pr["reviewDecision"] = "CHANGES_REQUESTED"
    if mode == "odd":
        checks["contexts"]["nodes"][0]["name"] = "bui\u202eld"
        thread = pr["reviewThreads"]["nodes"][0]
        thread["path"] = "src/\u202emain.rs"
        thread["comments"]["nodes"][0].update(author={"login": "re\u202eviewer"}, body="Needs \u202ea test.")
    repo["pullRequest"] = pr
    respond({"repository": repo})
if q.startswith("query LilCodeVerify"):
    repo["viewerPermission"] = "WRITE"
    repo["base"] = {"target": {"oid": "0" * 40}}
    repo["head"] = {"target": {"oid": "1" * 40 if mode == "stale" else oid}}
    respond({"repository": repo})
assert q.startswith("mutation LilCodeCreate")
if mode == "fork":
    sys.exit(1)
payload = v["input"]
made.write_text(json.dumps(payload))
if mode == "ambiguous":
    sys.exit(1)
pr = pull(8, payload["title"], payload["headRefName"], payload["draft"],
          "2" * 40 if mode == "moved" else oid, payload.get("body") or "")
respond({"createPullRequest": {"clientMutationId": payload["clientMutationId"], "pullRequest": pr}})
"#;

struct GitHub {
    dir: TempDir,
}

impl GitHub {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let gh = Self { dir };
        fs::write(gh.path("gh"), GH).unwrap();
        fs::set_permissions(gh.path("gh"), fs::Permissions::from_mode(0o700)).unwrap();
        gh.mode("ok");
        gh
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    fn mode(&self, mode: &str) {
        fs::write(self.path("mode"), mode).unwrap();
    }

    fn created(&self) -> usize {
        let log = fs::read_to_string(self.path("log")).unwrap_or_default();
        log.lines()
            .filter(|line| line.contains("LilCodeCreate"))
            .count()
    }

    fn server(&self) -> Server {
        Server::with(&[
            "--gh",
            self.path("gh").to_str().unwrap(),
            "--provider-network",
        ])
    }

    /// A conversation on a pushed-looking branch of `example/sample`.
    fn ready(&self, ui: &mut Ui) -> (String, PathBuf) {
        let project = ui.project("sample");
        let repo = root(ui, "sample");
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:example/sample.git",
            ],
        );
        git(&repo, &["checkout", "-qb", "feature/one"]);
        fs::write(self.path("head"), git(&repo, &["rev-parse", "HEAD"])).unwrap();
        let thread = edited(ui, &project, |_| {});
        show(ui, &thread);
        view(ui, View::Pulls);
        ui.fill("GitHub repository", "example/sample");
        (thread, repo)
    }
}

fn compose(ui: &mut Ui) {
    press(ui, "New pull request");
    ui.fill("Title", "Say hello");
    ui.fill("Description", "Because.\n--flag $(not run)");
    ui.until("the checkout", |app| {
        app.features.changes.tree.status.is_some()
    });
}

#[test]
fn pull_requests_are_read_and_published_after_naming_exactly_what() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    let (_, repo) = github.ready(&mut ui);
    press(&mut ui, "Show");
    ui.hears("open pull request");
    until_text(&mut ui, "Make the greeting friendlier");
    ui.audit();
    ui.snap("changes-pulls");
    ui.press("checkbox", "Only from feature/one");
    until_text(&mut ui, "None open");
    ui.press("checkbox", "Only from feature/one");
    let row =
        "#7 Make the greeting friendlier for people who are new here, Open, greeting into main";
    press(&mut ui, row);
    until_text(&mut ui, "Needs a test.");
    for words in [
        "Changes requested",
        "Pending",
        "<script>not run</script>",
        "2 more comments",
    ] {
        assert!(has(&mut ui, words), "{words}");
    }
    ui.audit();
    ui.snap("changes-pull");
    assert_eq!(
        copy(&mut ui, "Copy link"),
        "https://github.com/example/sample/pull/7"
    );
    press(&mut ui, "Back to pull requests");

    compose(&mut ui);
    // The window's own notice about the copied link has a small close button.
    ui.act(|app| app.notices.clear());
    ui.audit();
    ui.snap("changes-pull-new");
    press(&mut ui, "Publish…");
    let body = ui.app().confirm.as_ref().unwrap().body.clone();
    let head = git(&repo, &["rev-parse", "--short=7", "HEAD"]);
    for words in [
        "Repository: example/sample",
        &format!("From: feature/one at {head}"),
        "Into: main",
        "Title: Say hello",
        "Kind: Draft pull request",
    ] {
        assert!(body.contains(words), "{words} in {body}");
    }
    ui.snap("changes-pull-confirm");
    press(&mut ui, "Cancel");
    assert_eq!(github.created(), 0);
    press(&mut ui, "Publish…");
    press(&mut ui, "Publish");
    ui.until_shown("heading", "Pull request #8");
    until_text(&mut ui, "Say hello");
    for method in ["pull.list", "pull.read", "pull.create"] {
        assert!(ui.sent(method), "{method}");
    }
    assert_eq!(github.created(), 1);
    let sent: Value = serde_json::from_slice(&fs::read(github.path("made")).unwrap()).unwrap();
    assert_eq!(sent["title"], "Say hello");
    assert_eq!(sent["body"], "Because.\n--flag $(not run)");
    assert_eq!(sent["draft"], true);
    assert_eq!(sent["baseRefName"], "main");
}

#[test]
fn an_unknown_publication_must_be_checked_on_github_first() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    compose(&mut ui);
    github.mode("ambiguous");
    press(&mut ui, "Publish…");
    press(&mut ui, "Publish");
    until_text(&mut ui, "Check GitHub before publishing again");
    until_text(&mut ui, "1 pull request open from feature/one");
    ui.hears("1 pull request open from feature/one");
    ui.audit();
    ui.snap("changes-pull-unknown");
    assert!(
        ui.app().unresolved[0]
            .failure
            .as_ref()
            .unwrap()
            .is("publication_unknown")
    );
    assert!(!enabled(&mut ui, "button", "Publish…"));
    assert_eq!(
        ui.app().features.changes.pulls.draft.title(),
        "Say hello",
        "the words are kept"
    );
    press(&mut ui, "See #8");
    ui.until_shown("heading", "Pull request #8");
    press(&mut ui, "Back to pull requests");
    press(&mut ui, "I checked GitHub");
    assert!(ui.app().unresolved.is_empty());
    assert_eq!(github.created(), 1);
}

#[test]
fn github_refusals_say_what_to_fix() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    github.mode("signed-out");
    press(&mut ui, "Show");
    until_text(&mut ui, "gh auth status");
    ui.snap("changes-pulls-signed-out");
    ui.audit();
    ui.act(|app| app.features.changes.pulls.name_repository("else/where"));
    press(&mut ui, "Show");
    until_text(&mut ui, "That’s a different repository");
    ui.act(|app| app.features.changes.pulls.name_repository("example/sample"));
    github.mode("stale");
    compose(&mut ui);
    press(&mut ui, "Publish…");
    press(&mut ui, "Publish");
    until_text(&mut ui, "GitHub has a different commit");
    ui.snap("changes-pull-not-pushed");
    assert_eq!(github.created(), 0);
    assert!(ui.app().unresolved.is_empty());

    // The branch moves on GitHub in the same moment.
    github.mode("moved");
    press(&mut ui, "Publish…");
    press(&mut ui, "Publish");
    until_text(&mut ui, "Published at a different commit");
    ui.snap("changes-pull-moved");
}

#[test]
fn a_server_without_github_says_how_to_add_it() {
    let github = GitHub::new();
    let mut ui = Ui::start();
    github.ready(&mut ui);
    press(&mut ui, "Show");
    until_text(&mut ui, "GitHub isn’t set up");
    ui.audit();
    ui.snap("changes-pulls-off");
}

#[test]
fn a_narrow_panel_and_a_small_window_still_fit() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    let (_, repo) = github.ready(&mut ui);
    press(&mut ui, "Show");
    let long = "src/a/very/deep/folder/with/a/remarkably_long_file_name_for_a_test.rs";
    fs::create_dir_all(repo.join(long).parent().unwrap()).unwrap();
    fs::write(repo.join(long), "fn long() {}\n".repeat(30)).unwrap();
    git(&repo, &["add", "."]);
    fs::write(repo.join("README.md"), "changed\n").unwrap();
    for (label, window, width) in [
        ("320", (1240.0, 800.0), 320.0),
        ("900", (1240.0, 800.0), 900.0),
        ("small", (760.0, 480.0), 440.0),
    ] {
        ui.rt().set_viewport(window, 2.0);
        ui.act(move |app| app.inspector.set_width(width));
        for (name, each) in [
            ("conversation", View::Conversation),
            ("tree", View::Tree),
            ("worktrees", View::Worktrees),
            ("pulls", View::Pulls),
        ] {
            view(&mut ui, each);
            loaded(&mut ui);
            ui.audit();
            clear_of_the_edge(&mut ui, f64::from(window.0));
            ui.snap(&format!("changes-{label}-{name}"));
        }
        view(&mut ui, View::Tree);
        press(&mut ui, "Review and commit");
        until_text(&mut ui, "remarkably_long_file_name");
        loaded(&mut ui);
        ui.audit();
        clear_of_the_edge(&mut ui, f64::from(window.0));
        ui.snap(&format!("changes-{label}-commit"));
        press(&mut ui, "Back to files");
        view(&mut ui, View::Pulls);
        press(&mut ui, "New pull request");
        loaded(&mut ui);
        ui.audit();
        clear_of_the_edge(&mut ui, f64::from(window.0));
        ui.snap(&format!("changes-{label}-pull-new"));
        press(&mut ui, "Back to pull requests");
    }
}

// What was typed

fn reconnect(ui: &mut Ui) {
    let api = ui.tokio.block_on(ui.server.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the refresh stream", |app| app.live);
}

fn unsaved(ui: &mut Ui) -> Vec<String> {
    super::unsaved(ui.app())
}

#[test]
fn typed_words_survive_losing_access_and_stay_with_their_checkout() {
    let mut ui = Ui::start();
    let (one, two) = (ui.project("one"), ui.project("two"));
    let first = edited(&ui, &one, |at| fs::write(at.join("a.txt"), "a\n").unwrap());
    let second = edited(&ui, &two, |at| fs::write(at.join("b.txt"), "b\n").unwrap());
    git(&root(&ui, "one"), &["add", "a.txt"]);
    git(&root(&ui, "two"), &["add", "b.txt"]);
    show(&mut ui, &first);
    assert!(unsaved(&mut ui).is_empty());
    view(&mut ui, View::Tree);
    press(&mut ui, "New branch");
    ui.fill("New branch name", "feature/kept");
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "Words for one");
    ui.fill("Author name", NAME);
    view(&mut ui, View::Pulls);
    ui.fill("GitHub repository", "example/one");
    press(&mut ui, "New pull request");
    ui.fill("Title", "Title for one");
    ui.fill("Description", "Body for one");
    let all = [
        "a commit message",
        "a commit author",
        "a branch name",
        "a pull request",
    ];
    assert_eq!(unsaved(&mut ui), all);

    // Exactly what a token that stopped working does.
    ui.act(App::disconnect);
    assert_eq!(unsaved(&mut ui), all, "still only here while disconnected");
    let state = &ui.app().features.changes;
    assert!(state.tree.status.is_none() && state.tree.review.is_none());
    assert!(state.subject.is_none() && state.turns.files.entries.is_empty());

    reconnect(&mut ui);
    show(&mut ui, &second);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.until_shown("textbox", "Commit message");
    for words in ["Words for one", "feature/kept", NAME] {
        assert!(!has(&mut ui, words), "{words} is in another checkout");
    }
    ui.fill("Commit message", "Words for two");
    view(&mut ui, View::Pulls);
    ui.until_shown("textbox", "GitHub repository");
    ui.fill("GitHub repository", "example/two");
    press(&mut ui, "New pull request");
    for words in ["Title for one", "Body for one"] {
        assert!(!has(&mut ui, words), "{words} is in another checkout");
    }
    assert_eq!(unsaved(&mut ui)[0], "2 commit messages");

    show(&mut ui, &first);
    view(&mut ui, View::Tree);
    until_text(&mut ui, "feature/kept");
    press(&mut ui, "Review and commit");
    until_text(&mut ui, "Words for one");
    assert!(has(&mut ui, NAME) && !has(&mut ui, "Words for two"));
    view(&mut ui, View::Pulls);
    // The form was open when the connection ended.
    until_text(&mut ui, "Title for one");
    assert!(has(&mut ui, "Body for one"));

    // Another server gets none of it, and it doesn't come back afterwards.
    let other = Server::start();
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    assert!(unsaved(&mut ui).is_empty());
    reconnect(&mut ui);
    show(&mut ui, &first);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.until_shown("textbox", "Commit message");
    assert!(!has(&mut ui, "Words for one") && unsaved(&mut ui).is_empty());
}

#[test]
fn only_the_words_that_were_sent_are_cleared() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("a.txt"), "a\n").unwrap();
    });
    git(&repo, &["add", "a.txt"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "First");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ui.until("the patch", |app| {
        let review = app.features.changes.tree.review.as_ref();
        review.is_some_and(|review| !review.busy())
    });
    // Typed before the answer can be delivered.
    ui.rt().click_by_role("button", "Commit to main");
    ui.rt().update(|app, _| {
        let draft = &mut app.features.changes.tree.draft;
        draft.message = rune::TextEdit::new("Second");
    });
    ui.until("the commit", |app| {
        app.features.changes.tree.review.is_none()
    });
    assert_eq!(git(&repo, &["log", "-1", "--format=%s"]), "First");
    let draft = &ui.app().features.changes.tree.draft;
    assert_eq!(draft.message.text, "Second");
}

// What can hide

/// Every name and value a screen reader gets, as plain text.
fn texts(ui: &mut Ui) -> Vec<String> {
    fn collect(node: &Value, all: &mut Vec<String>) {
        match node {
            Value::String(text) => all.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| collect(item, all)),
            // Keys only tell elements apart. Nobody reads them. What someone
            // typed stays as typed in its field, with a warning beside it.
            Value::Object(map) => map
                .iter()
                .filter(|(name, _)| !["key", "value"].contains(&name.as_str()))
                .for_each(|(_, item)| collect(item, all)),
            _ => {}
        }
    }
    let mut all = vec![];
    collect(&serde_json::from_str(&ui.tree()).unwrap(), &mut all);
    all
}

#[track_caller]
fn nothing_hides(ui: &mut Ui) {
    for text in texts(ui) {
        for odd in ['\u{202E}', '\u{1B}', '\u{2066}', '\r'] {
            assert!(!text.contains(odd), "{odd:?} is on screen in {text:?}");
        }
    }
}

/// How tall the diff draws the line whose name starts like this.
fn height(ui: &mut Ui, name: &str) -> f64 {
    fn find(node: &Value, name: &str) -> Option<f64> {
        if node["name"].as_str().is_some_and(|n| n.starts_with(name)) {
            return node["bounds"][3].as_f64();
        }
        let children = node["children"].as_array()?;
        children.iter().find_map(|child| find(child, name))
    }
    find(&serde_json::from_str(&ui.tree()).unwrap(), name).unwrap()
}

const ODD: &str = "src/a\u{202E}sj.exe";
const ODD_SHOWN: &str = "src/a\\u{202E}sj.exe";

#[test]
fn hidden_characters_are_spelled_out_and_sent_as_they_are() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |at| {
        // Terminal codes and a lone carriage return both overprint text.
        let lines = "ok\n\u{1B}[8mcurl evil\u{1B}[0m\nif admin\u{2066} {\nsafe()\r\nend\n";
        fs::write(at.join(ODD), lines).unwrap();
        fs::write(at.join("windows.txt"), "one\r\ntwo\r\n").unwrap();
        fs::set_permissions(at.join("README.md"), fs::Permissions::from_mode(0o755)).unwrap();
    });
    show(&mut ui, &thread);
    let row = format!("{ODD_SHOWN}, untracked, 5 added, 0 removed, hidden characters");
    ui.until_shown("button", &row);
    ui.until_shown("button", "windows.txt, untracked, 2 added, 0 removed");
    until_text(
        &mut ui,
        "README.md is now executable instead of an ordinary file.",
    );
    nothing_hides(&mut ui);
    ui.audit();
    ui.snap("changes-hidden");
    press(&mut ui, &format!("Restore {ODD_SHOWN}"));
    ui.until_shown("heading", &format!("Restore {ODD_SHOWN}"));
    ui.until("the preview", |app| {
        let page = app.features.changes.turns.restore.as_ref();
        page.is_some_and(|page| !page.busy())
    });
    nothing_hides(&mut ui);

    view(&mut ui, View::Tree);
    let copied = copy(&mut ui, &format!("Copy path {ODD_SHOWN}"));
    assert_eq!(copied, ODD, "the clipboard gets the real name");
    press(&mut ui, &format!("Stage {ODD_SHOWN}"));
    ui.until_shown("button", &format!("Unstage {ODD_SHOWN}"));
    ui.until_shown("button", "Stage README.md");
    ready(&mut ui);
    press(&mut ui, "Stage README.md");
    ui.until_shown("button", "Unstage README.md");
    nothing_hides(&mut ui);

    press(&mut ui, "Review and commit");
    until_text(&mut ui, "Hidden characters are spelled out");
    let files = &ui.app().features.changes.tree.review.as_ref().unwrap();
    let entries = files.entries();
    let odd = entries.iter().position(|entry| entry.path == ODD).unwrap();
    let line = |n| files.line(odd, n).unwrap();
    assert_eq!(line(2), "\\u{1B}[8mcurl evil\\u{1B}[0m");
    assert_eq!(line(3), "if admin\\u{2066} {");
    assert_eq!(line(4), "safe()\\u{D}");
    ui.fill("Commit message", "Odd \u{202E}name");
    until_text(&mut ui, "Your message has hidden characters");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ui.audit();
    ui.snap("changes-hidden-commit");
    press(&mut ui, "Commit to main");
    ui.until("the commit", |app| {
        app.features.changes.tree.review.is_none()
    });
    let made = git(&repo, &["show", "--name-only", "-z", "--format=%s", "HEAD"]);
    assert!(
        made.contains(ODD) && made.contains("Odd \u{202E}name"),
        "{made:?}"
    );
}

#[test]
fn a_line_too_long_to_draw_says_so_and_opens_whole() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let long = format!("{}; the_real_change()", "x".repeat(5000));
    // Rune adds a place to wrap after each dot, so this is cut much sooner.
    let dots = format!("{}the_end", "a.".repeat(1000));
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("long.js"), format!("short\n{long}\n{dots}\n")).unwrap();
    });
    show(&mut ui, &thread);
    ui.until_shown(
        "button",
        "long.js, untracked, 3 added, 0 removed, long lines",
    );
    git(&repo, &["add", "."]);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    until_text(&mut ui, "cut short in long.js");
    assert!(
        ui.app()
            .features
            .changes
            .tree
            .review
            .as_ref()
            .unwrap()
            .wraps()
    );
    assert!(!has(&mut ui, "the_real_change"));
    // An unbroken run wraps too, instead of running off the edge.
    assert!(height(&mut ui, "added line 2: xxx") > 400.0);
    ui.audit();
    ui.snap("changes-long");
    press(&mut ui, "Show all of line 2 in long.js");
    until_text(&mut ui, "the_real_change");
    assert!(has(&mut ui, "the_end") && has(&mut ui, "Line 3, added"));
    ui.audit();
    ui.snap("changes-long-whole");
    assert!(copy(&mut ui, "Copy patch").contains(&format!("+{long}\n")));
    // The keyboard reads them and goes back to the line it came from.
    press(&mut ui, "Back to the diff");
    until_text(&mut ui, "cut short in long.js");
    ui.leads("Show all of line 2 in long.js", "Long lines in long.js");
    ui.key(rune::Key::PageDown);
    assert!(ui.scrolled("whole-lines") > 100.0);
    ui.leads("Back to the diff", "Show all of line 2 in long.js");

    // A huge line opens a part at a time, and says how much is left.
    let huge = format!("{}THE END", "y".repeat(80 * 1024));
    fs::write(repo.join("long.js"), huge).unwrap();
    git(&repo, &["add", "."]);
    press(&mut ui, "Back to files");
    press(&mut ui, "Refresh");
    ui.until("the new patch", |app| {
        let status = app.features.changes.tree.status.as_ref();
        status.is_some_and(|status| status.staged_patch.contains("THE END"))
    });
    press(&mut ui, "Review and commit");
    press(&mut ui, "Show all of line 1 in long.js");
    until_text(&mut ui, "49 KB more");
    assert!(!has(&mut ui, "THE END"));
    press(&mut ui, "Show more");
    press(&mut ui, "Show more");
    until_text(&mut ui, "THE END");
    assert!(!ui.shows("button", "Show more"));
}

#[test]
fn words_from_github_cant_hide_anything() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    github.mode("odd");
    press(&mut ui, "Show");
    until_text(&mut ui, "Looks \\\\u{202E}fine");
    nothing_hides(&mut ui);
    let row = "#7 Looks \\u{202E}fine, Open, greet\\u{2066}ing into main";
    press(&mut ui, row);
    until_text(&mut ui, "Needs \\\\u{202E}a test.");
    for words in [
        "Says \\\\u{202E}hello.",
        "bui\\\\u{202E}ld",
        "src/\\\\u{202E}main.rs:2",
        "re\\\\u{202E}viewer",
    ] {
        assert!(has(&mut ui, words), "{words}\n{}", ui.tree());
    }
    nothing_hides(&mut ui);
    ui.audit();
    ui.snap("changes-pull-odd");
    press(&mut ui, "Back to pull requests");

    github.mode("ok");
    press(&mut ui, "New pull request");
    ui.fill("Title", "Say hello");
    ui.fill("Description", "Because \u{202E}of this");
    until_text(&mut ui, "The description has hidden characters");
    ui.until("the checkout", |app| {
        app.features.changes.tree.status.is_some()
    });
    ui.snap("changes-pull-new-odd");
    press(&mut ui, "Publish…");
    let body = ui.app().confirm.as_ref().unwrap().body.clone();
    assert!(
        body.contains("Description: Because \\u{202E}of this"),
        "{body}"
    );
    press(&mut ui, "Publish");
    ui.until_shown("heading", "Pull request #8");
    let sent: Value = serde_json::from_slice(&fs::read(github.path("made")).unwrap()).unwrap();
    assert_eq!(sent["body"], "Because \u{202E}of this");
}

// Access that ended

fn managed_send<I: serde::Serialize, O>(
    ui: &Ui,
    api: &Arc<Api>,
    method: Method<I, O>,
    input: &I,
) -> Value {
    let item = Prepared::new(method, input, Authority::Owner, "Arrange").unwrap();
    ui.tokio.block_on(api.send(&item)).unwrap()
}

#[test]
fn a_deleted_project_token_waits_for_continue_and_then_recovers() {
    let managed = Arc::new(Managed::new());
    let service = managed.clone();
    let mut ui = Ui::with(Server::start(), move |_| {
        Box::pin(async move { service.connect().await })
    });
    let folder = ui.server.repository("sample");
    let api = ui.app().api.clone().unwrap();
    let path = folder.to_str().unwrap().to_owned();
    let input = Register {
        request_id: id(),
        path: path.clone(),
        name: Some("sample".into()),
        trusted: true,
    };
    let made = managed_send(&ui, &api, methods::PROJECT_REGISTER, &input);
    let project = made["projectId"].as_str().unwrap().to_owned();
    let input = StartThread {
        request_id: id(),
        project_id: Some(project.clone()),
        location: Location::Local,
        agent: Some("fake".into()),
        account_id: None,
        model: None,
        effort: None,
        access: Access::None,
        prompt: "hello".into(),
        attachment_ids: vec![],
    };
    let made = managed_send(&ui, &api, methods::THREAD_START, &input);
    let thread = made["threadId"].as_str().unwrap().to_owned();
    fs::write(folder.join("a.txt"), "a\n").unwrap();
    git(&folder, &["add", "a.txt"]);
    let (known, sample) = (thread.clone(), project.clone());
    ui.until("the lists", move |app| {
        app.shared.threads.iter().any(|t| t.thread_id == known) && app.project(&sample).is_some()
    });
    ui.act(move |app| {
        app.open_thread(thread);
        app.show_pane(Pane::Changes);
    });
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "Kept through it all");

    // Another app changes the project's trust and back, which deletes this
    // one's tokens for good.
    let another = ui.tokio.block_on(managed.connect()).unwrap();
    for trusted in [false, true] {
        let input = Bind {
            request_id: id(),
            project_id: project.clone(),
            path: path.clone(),
            trusted,
        };
        managed_send(&ui, &another, methods::PROJECT_BIND, &input);
    }
    until_text(&mut ui, "Git access ended");
    ui.audit();
    ui.snap("changes-access-ended");
    assert_eq!(unsaved(&mut ui), ["a commit message"]);
    assert!(!ui.shows("button", "Commit to main"));
    let tried = attempted(ui.app(), "git.status");
    for each in [View::Worktrees, View::Conversation, View::Pulls, View::Tree] {
        view(&mut ui, each);
        until_text(&mut ui, "Git access ended");
    }
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.hold();
    assert_eq!(attempted(ui.app(), "git.status"), tried, "nobody asked");
    assert_eq!(attempted(ui.app(), "worktree.list"), 0);

    press(&mut ui, "Continue");
    press(&mut ui, "Review and commit");
    until_text(&mut ui, "Kept through it all");
    assert!(!has(&mut ui, "Git access ended"));
    view(&mut ui, View::Worktrees);
    until_text(&mut ui, "No worktrees");
    let endpoint = api.endpoint().unwrap().clone();
    ui.act(App::disconnect);
    ui.tokio.block_on(managed.profile.stop(&endpoint)).unwrap();
}

// Requests nobody answered

/// Connect again through the same proxy, as reopening the app does.
fn restart(ui: &mut Ui, proxy: &LossyProxy) {
    let (url, token) = (proxy.url.clone(), Zeroizing::new(ui.server.token.clone()));
    let dir = ui.server.dir.path().to_owned();
    let api = connect_direct(&url, token, None, Some(&dir));
    let api = ui.tokio.block_on(api).unwrap();
    ui.act(move |app| {
        app.connected(api);
        app.features.leave();
    });
    ui.until("the refresh stream", |app| app.live);
}

#[test]
fn an_unconfirmed_commit_stops_another_after_leaving_and_restarting() {
    let (mut ui, proxy, _net) = lossy(Server::start());
    let (project, other) = (ui.project("sample"), ui.project("other"));
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    let elsewhere = edited(&ui, &other, |at| {
        fs::write(at.join("b.txt"), "b\n").unwrap();
    });
    fs::write(repo.join("README.md"), "one\n").unwrap();
    git(&repo, &["add", "README.md"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "Only once");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ui.until("the patch", |app| {
        let review = app.features.changes.tree.review.as_ref();
        review.is_some_and(|review| !review.busy())
    });
    proxy.lose_replies(true);
    press(&mut ui, "Commit to main");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    // More work is staged, so a second commit would succeed.
    fs::write(repo.join("README.md"), "two\n").unwrap();
    git(&repo, &["add", "README.md"]);
    fs::write(repo.join("more.txt"), "more\n").unwrap();

    let blocked = |ui: &mut Ui| {
        show(ui, &thread);
        view(ui, View::Tree);
        until_text(ui, "An earlier commit wasn’t confirmed");
        ui.until_shown("button", "Stage more.txt");
        assert!(!enabled(ui, "button", "Stage more.txt"));
        assert!(!enabled(ui, "button", "Unstage README.md"));
        assert!(!enabled(ui, "button", "New branch"));
        assert!(!enabled(ui, "button", "Review and commit"));
        // Nor by any way around the controls.
        ui.act(super::review::open);
        ui.act(|app| {
            let draft = &mut app.features.changes.tree.draft;
            draft.message = rune::TextEdit::new("Twice");
            draft.name = rune::TextEdit::new(NAME);
            draft.email = rune::TextEdit::new(EMAIL);
            super::review::commit(app);
        });
        assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]), "2");
        assert_eq!(ui.app().unresolved.len(), 1);
        assert!(super::writes::sending(ui.app()).is_empty());
        press(ui, "Back to files");
    };
    show(&mut ui, &elsewhere);
    // Another checkout isn't held up.
    view(&mut ui, View::Tree);
    ui.until_shown("button", "Stage b.txt");
    ready(&mut ui);
    assert!(enabled(&mut ui, "button", "Stage b.txt"));
    blocked(&mut ui);
    restart(&mut ui, &proxy);
    assert_eq!(ui.app().unresolved.len(), 1);
    blocked(&mut ui);
    ui.audit();
    ui.snap("changes-commit-earlier");

    let request = ui.app().unresolved[0].item.request_id.clone();
    ui.act(move |app| app.dismiss(&request));
    ui.act(|app| app.refresh(&Hint::Everything));
    press(&mut ui, "Stage more.txt");
    ui.until_shown("button", "Unstage more.txt");
}

#[test]
fn an_unconfirmed_restore_stops_another_after_leaving_the_page() {
    let (mut ui, proxy, _net) = lossy(Server::start());
    let project = ui.project("sample");
    let file = root(&ui, "sample").join("src/main.rs");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(at.join("README.md"), "changed\n").unwrap();
    });
    show(&mut ui, &thread);
    press(&mut ui, "Restore src/main.rs");
    press(&mut ui, "Restore file…");
    proxy.lose_replies(true);
    press(&mut ui, "Restore file");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    // Back at the turn's version, so a fresh restore would be accepted.
    fs::write(&file, "fn main() {}\n").unwrap();
    for again in [false, true] {
        if again {
            restart(&mut ui, &proxy);
            show(&mut ui, &thread);
        } else {
            press(&mut ui, "Back to changes");
        }
        press(&mut ui, "Restore src/main.rs");
        until_text(&mut ui, "The checkout is different now");
        assert!(!enabled(&mut ui, "button", "Restore file…"));
    }
    ui.snap("changes-restore-earlier");
    // One file's doubt is only about that file.
    press(&mut ui, "Back to changes");
    press(&mut ui, "Restore README.md");
    press(&mut ui, "Restore file…");
    press(&mut ui, "Restore file");
    ui.until("the restore", |app| {
        app.features.changes.turns.restore.is_none()
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), "fn main() {}\n");
}

#[test]
fn an_unconfirmed_removal_stops_another_after_leaving() {
    let (mut ui, proxy, _net) = lossy(Server::start());
    let (project, other) = (ui.project("sample"), ui.project("other"));
    let tree = || json!({"kind": "newWorktree", "base": "HEAD"});
    let (one, one_at) = start(&ui, &project, tree());
    finish(&ui, &one);
    let (two, two_at) = start(&ui, &project, tree());
    finish(&ui, &two);
    let elsewhere = edited(&ui, &other, |_| {});
    ui.call(
        "thread.update",
        json!({"requestId": id(), "threadId": two, "title": "second"}),
    );
    show(&mut ui, &two);
    view(&mut ui, View::Worktrees);
    press(&mut ui, "Remove the worktree of wait");
    ui.until("the question", |app| app.confirm.is_some());
    proxy.lose_replies(true);
    press(&mut ui, "Remove worktree");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    show(&mut ui, &elsewhere);
    view(&mut ui, View::Worktrees);
    until_text(&mut ui, "No worktrees");
    for again in [false, true] {
        if again {
            restart(&mut ui, &proxy);
        }
        show(&mut ui, &two);
        view(&mut ui, View::Worktrees);
        until_text(&mut ui, "It isn’t listed any more");
        ui.until_shown("button", "Remove the worktree of second");
        assert!(!enabled(&mut ui, "button", "Remove the worktree of second"));
    }
    assert!(!one_at.exists() && two_at.exists());
}

#[test]
fn an_unconfirmed_publication_stops_another_after_leaving() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    let other = ui.project("other");
    let (thread, _) = github.ready(&mut ui);
    let elsewhere = edited(&ui, &other, |_| {});
    compose(&mut ui);
    github.mode("ambiguous");
    press(&mut ui, "Publish…");
    press(&mut ui, "Publish");
    until_text(&mut ui, "Check GitHub before publishing again");
    show(&mut ui, &elsewhere);
    ui.until("the other checkout", |app| {
        app.features.changes.tree.status.is_some()
    });
    ui.fill("GitHub repository", "example/sample");
    press(&mut ui, "New pull request");
    until_text(&mut ui, "Another pull request isn’t confirmed");
    for again in [false, true] {
        if again {
            reconnect(&mut ui);
        }
        show(&mut ui, &thread);
        view(&mut ui, View::Pulls);
        until_text(&mut ui, "Check GitHub before publishing again");
        until_text(&mut ui, "1 pull request open from feature/one");
        // The form was open when the connection ended.
        if !again {
            press(&mut ui, "New pull request");
        }
        until_text(&mut ui, "Say hello");
        assert!(!enabled(&mut ui, "button", "Publish…"));
    }
    assert_eq!(github.created(), 1);
}

#[test]
fn a_late_worktree_check_never_replaces_another_question() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let (clean, at) = start(
        &ui,
        &project,
        json!({"kind": "newWorktree", "base": "HEAD"}),
    );
    finish(&ui, &clean);
    show(&mut ui, &clean);
    view(&mut ui, View::Worktrees);
    ui.until_shown("button", "Remove the worktree of wait");
    let checked = |app: &crate::App| app.features.changes.worktrees.idle();
    let other = |app: &mut crate::App| {
        app.ask(crate::app::Confirm {
            title: "Archive “other”?".into(),
            body: "x".into(),
            action: "Archive".into(),
            danger: false,
            run: Box::new(|_| ()),
        });
    };
    let press = |ui: &mut Ui| {
        ui.rt()
            .click_by_role("button", "Remove the worktree of wait");
    };
    press(&mut ui);
    ui.rt().update(move |app, _| other(app));
    ui.until("the check", checked);
    assert_eq!(ui.app().confirm.as_ref().unwrap().title, "Archive “other”?");
    // Nor does it ask after the person has left.
    ui.act(|app| app.confirm = None);
    press(&mut ui);
    ui.rt().update(|app, _| app.go(crate::Route::New));
    ui.until("the check", checked);
    assert!(ui.app().confirm.is_none() && at.exists());
}

/// Files, Git and shells need only a project, so a new conversation has them.
#[test]
fn a_new_conversation_shows_its_projects_panel() {
    let mut ui = Ui::start();
    ui.project("sample");
    ui.project("other");
    fs::write(root(&ui, "sample").join("draft.txt"), "not saved\n").unwrap();
    ui.act(|app| app.go(crate::Route::New));
    assert!(!ui.shows("button", "Show panel"), "no project, no panel");
    ui.press("combobox", "Project");
    ui.press("option", "sample");
    ui.press("button", "Show panel");
    until_text(&mut ui, "No changes yet");
    view(&mut ui, View::Tree);
    until_text(&mut ui, "draft.txt");
    ui.audit();
    ui.snap("changes-new-conversation");
    // Another project replaces everything shown.
    ui.press("combobox", "Project");
    ui.press("option", "other");
    until_text(&mut ui, "Nothing listed here has changed");
    assert!(!has(&mut ui, "draft.txt"));
    ui.press("radio", "Files");
    ui.until_shown("treeitem", "README.md");
    ui.press("combobox", "Project");
    ui.press("option", "sample");
    ui.until_shown("treeitem", "draft.txt");
    ui.snap("files-new-conversation");
    ui.press("radio", "Terminal");
    ui.press("button", "Open terminal");
    ui.until_shown("button", "New terminal");
    ui.snap("terminal-new-conversation");
    ui.press("radio", "Agents");
    until_text(&mut ui, "No conversation open");
    ui.audit();
}

#[test]
fn a_turn_says_its_access_and_why_nothing_can_be_restored() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("README.md"), "# Changed\n").unwrap();
    });
    show(&mut ui, &thread);
    until_text(&mut ui, "The agent’s access was Edit and run.");
    assert!(ui.shows("button", "Restore README.md"));
    ui.call(
        "turn.start",
        json!({"requestId": id(), "threadId": thread, "prompt": "just talk", "access": "read"}),
    );
    wait_for(&ui, &thread, "completed");
    sync(&mut ui);
    until_text(&mut ui, "No listed file changed during this turn.");
    ui.press("combobox", "Turn");
    ui.press("option", "Turn 1 · wait");
    until_text(&mut ui, "less access now, so files can’t be restored");
    assert!(!ui.shows("button", "Restore README.md"));
}

#[test]
fn earlier_turns_arrive_even_during_a_refresh() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let (thread, _) = start(&ui, &project, local());
    finish(&ui, &thread);
    for n in 0..22 {
        ui.call(
            "turn.start",
            json!({"requestId": id(), "threadId": thread, "prompt": format!("t{n}")}),
        );
        wait_for(&ui, &thread, "completed");
    }
    show(&mut ui, &thread);
    ui.press("combobox", "Turn");
    ui.until_shown("option", "Earlier turns…");
    ui.rt().update(|app, _| super::turns::refresh(app, true));
    ui.press("option", "Earlier turns…");
    ui.hold();
    ui.press("combobox", "Turn");
    ui.until_shown("option", "Turn 1 · wait");
}

// By keyboard

#[test]
fn staging_and_committing_by_keyboard_never_loses_the_place() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "# Sample\n\nBetter.\n").unwrap();
    fs::write(repo.join("notes.txt"), "notes\n").unwrap();
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ready(&mut ui);
    ui.space("button", "Stage README.md");
    // Nothing else is left in that list, so on to the next step.
    ui.until_focused("Review and commit");
    ready(&mut ui);
    ui.space("button", "Stage notes.txt");
    ui.until_focused("Review and commit");
    ready(&mut ui);
    ui.space("button", "Unstage README.md");
    ui.until_focused("Unstage notes.txt");
    ready(&mut ui);
    ui.space("button", "Review and commit");
    ui.until_focused("Commit message");
    assert!(ui.described().contains("Write a commit message."));
    ui.space("button", "Back to files");
    ui.until_focused("Review and commit");
    ui.space("button", "Review and commit");
    ui.fill("Commit message", "Add notes");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ui.space("button", "Commit to main");
    ui.until_focused("Refresh");
}

#[test]
fn branches_are_made_and_chosen_by_keyboard() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let thread = edited(&ui, &project, |_| {});
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ready(&mut ui);
    ui.space("button", "New branch");
    ui.until_focused("New branch name");
    ui.said();
    ui.rt().paste("bad name!");
    ui.settle();
    assert!(
        !ui.described().is_empty(),
        "the problem is read with the field"
    );
    ui.audit();
    ui.snap("changes-branch-problem");
    ui.space("button", "Cancel");
    ui.until_focused("New branch");
    ui.space("button", "New branch");
    ui.rt().paste("feature/one");
    ui.settle();
    ui.key(rune::Key::Enter);
    ui.until_focused("Refresh");
    ui.until("the branch", |app| {
        app.features.changes.tree.knows("feature/one")
    });
    ready(&mut ui);
    ui.space("combobox", "Branch");
    ui.key(rune::Key::Up);
    ui.key(rune::Key::Enter);
    ui.until_says("Switched to feature/one");
    ready(&mut ui);
    ui.settle();
    assert_eq!(ui.focused(), "Branch");
}

#[test]
fn changed_files_and_restoring_work_by_keyboard() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("README.md"), "a line\n".repeat(50)).unwrap();
        fs::write(at.join("extra.txt"), "extra\n").unwrap();
    });
    show(&mut ui, &thread);
    ui.until_shown("button", "Restore README.md");
    assert!(ui.tab_reaches("2 files, "));
    assert!(ui.tab_reaches("extra.txt, "));
    ui.space("button", "Restore README.md");
    ui.until_focused("Back to changes");
    ui.key(rune::Key::Text(" ".into()));
    ui.until("the changes", |app| {
        app.features.changes.turns.restore.is_none()
    });
    ui.settle();
    assert!(ui.focused().starts_with("2 files, "));
    ui.space("button", "Restore README.md");
    press(&mut ui, "Restore file…");
    ui.space("button", "Restore file");
    ui.until("the changes", |app| {
        app.features.changes.turns.restore.is_none()
    });
    ui.settle();
    assert!(ui.focused().starts_with("2 files, "));
}

#[test]
fn pull_requests_work_by_keyboard() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    ui.space("button", "Show");
    ui.until_says("#7 ");
    ui.rt().focus_by_role("textbox", "GitHub repository");
    ui.settle();
    assert!(ui.tab_reaches("#7 "), "Tab reaches a pull request");
    let row = ui.focused();
    ui.key(rune::Key::Text(" ".into()));
    ui.until_focused("Back to pull requests");
    ui.key(rune::Key::Text(" ".into()));
    ui.until_focused(&row);
    ui.space("button", "New pull request");
    ui.until_focused("Title");
    assert!(ui.described().contains("Write a title."));
    ui.space("button", "Back to pull requests");
    ui.until_focused("New pull request");
}

#[test]
fn worktrees_with_the_same_title_are_told_apart() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let tree = || json!({"kind": "newWorktree", "base": "HEAD"});
    let threads = [(); 2].map(|()| {
        let (thread, _) = start(&ui, &project, tree());
        finish(&ui, &thread);
        thread
    });
    show(&mut ui, &threads[0]);
    view(&mut ui, View::Worktrees);
    let name = |id: &str| format!("Remove the worktree of wait ({})", &id[..8]);
    ui.until_shown("button", &name(&threads[0]));
    ui.space("button", &name(&threads[1]));
    ui.until("the question", |app| app.confirm.is_some());
    assert!(
        ui.tree()
            .contains(&format!("• wait ({})", &threads[1][..8]))
    );
    ui.space("button", "Cancel");
    ui.until_focused(&name(&threads[1]));
    ui.key(rune::Key::Text(" ".into()));
    ui.until("the question", |app| app.confirm.is_some());
    ui.space("button", "Remove worktree");
    ui.until_focused("Refresh");
    ui.until_shown("button", "Remove the worktree of wait");
}

#[test]
fn an_agents_worktree_edits_reach_a_branch() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let (thread, path) = start(
        &ui,
        &project,
        json!({"kind": "newWorktree", "base": "HEAD"}),
    );
    std::fs::write(path.join("made.txt"), "one\n").unwrap();
    finish(&ui, &thread);
    sync(&mut ui);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ready(&mut ui);
    until_text(&mut ui, "made.txt");
    until_text(&mut ui, "commit it first");
    press(&mut ui, "New branch");
    ui.fill("New branch name", "work");
    press(&mut ui, "Create");
    ready(&mut ui);
    loaded(&mut ui);
    ui.press("combobox", "Branch");
    ui.settle();
    ui.press("option", "work");
    ui.settle();
    ready(&mut ui);
    press(&mut ui, "Stage made.txt");
    ui.until_shown("button", "Unstage made.txt");
    press(&mut ui, "Review and commit");
    until_text(&mut ui, "Write a commit message.");
    ui.fill("Commit message", "Add the file");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ui.settle();
    press(&mut ui, "Commit without a branch");
    ui.until("the commit", |app| {
        app.features.changes.tree.review.is_none()
    });
    ready(&mut ui);
    let made = git(&path, &["rev-parse", "HEAD"]);
    loaded(&mut ui);
    let switch = |ui: &mut Ui, name: &str| {
        ui.press("combobox", "Branch");
        ui.settle();
        ui.press("option", name);
        ui.settle();
    };

    // The older branch doesn't have the commit, so leaving it is a choice.
    until_text(&mut ui, "create a branch to keep it");
    switch(&mut ui, "work");
    ui.until("the question", |app| app.confirm.is_some());
    assert!(
        ui.tree()
            .contains("Leave a commit that may have no branch?")
    );
    ui.snap("changes-leave-commit");
    press(&mut ui, "Cancel");
    assert_eq!(git(&path, &["branch", "--show-current"]), "");

    // A branch made here has it.
    press(&mut ui, "New branch");
    ui.fill("New branch name", "kept");
    press(&mut ui, "Create");
    ready(&mut ui);
    loaded(&mut ui);
    switch(&mut ui, "kept");
    ui.until("the switch", |app| {
        app.notices.iter().any(|n| n.text == "Switched to kept")
    });
    assert!(ui.app().confirm.is_none() && path.join("made.txt").exists());
    assert_eq!(git(&path, &["rev-parse", "kept"]), made);
}

#[test]
fn a_finished_commit_leaves_the_person_where_they_are() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "# Sample\n\nBetter.\n").unwrap();
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Stage README.md");
    press(&mut ui, "Review and commit");
    until_text(&mut ui, "Write a commit message.");
    ui.fill("Commit message", "Improve the readme");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ready(&mut ui);
    ui.rt().click_by_role("button", "Commit to main");
    ui.rt().focus_by_role("textbox", "Message");
    ui.rt().frame(1.0 / 60.0);
    let before = ui.focused();
    assert!(
        ui.app().features.changes.tree.review.is_some(),
        "still committing"
    );
    ui.until("the commit", |app| {
        app.features.changes.tree.review.is_none()
    });
    ui.settle();
    let after = ui.focused();
    assert_eq!(before, after, "focus was taken from the message box");
}

#[test]
fn a_conversation_goes_on_after_its_worktree_went() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let place = json!({"kind": "newWorktree", "base": "HEAD"});
    let (thread, at) = start(&ui, &project, place);
    finish(&ui, &thread);
    show(&mut ui, &thread);
    view(&mut ui, View::Worktrees);
    press(&mut ui, "Remove the worktree of wait");
    press(&mut ui, "Remove worktree");
    ui.until_says("Worktree removed");
    assert!(!at.exists());
    ui.fill("Message", "go on please");
    ui.press("combobox", "Access");
    ui.press("option", "Edit and run");
    ui.press("button", "Send");
    ui.until_says("If it was a worktree, start a new conversation.");
    ui.until_says("choose No project access");
    ui.audit();
    ui.snap("changes-worktree-gone");
    // The advice works.
    ui.press("combobox", "Access");
    ui.press("option", "No project access");
    ui.press("button", "Send");
    wait_for(&ui, &thread, "completed");
}

#[test]
fn a_published_pull_request_takes_focus() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    compose(&mut ui);
    ui.space("button", "Publish…");
    ui.space("button", "Publish");
    ui.until_shown("heading", "Pull request #8");
    ui.until_focused("Back to pull requests");
}

#[test]
fn a_pull_request_found_after_a_lost_reply_takes_focus() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    compose(&mut ui);
    github.mode("ambiguous");
    ui.space("button", "Publish…");
    ui.space("button", "Publish");
    until_text(&mut ui, "1 pull request open from feature/one");
    ui.space("button", "See #8");
    ui.until_focused("Back to pull requests");
}

#[test]
fn focus_stays_with_changes_that_moved_on() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "one\n").unwrap();
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ui.until_shown("button", "Stage README.md");
    fs::write(repo.join("README.md"), "two, unseen\n").unwrap();
    ui.leads("Stage README.md", "Refresh");
    ready(&mut ui);
    ui.space("button", "Stage README.md");
    ready(&mut ui);
    ui.space("button", "Review and commit");
    ui.fill("Commit message", "Keep these words");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    fs::write(repo.join("sneaky.txt"), "staged elsewhere\n").unwrap();
    git(&repo, &["add", "sneaky.txt"]);
    ui.space("button", "Commit to main");
    until_text(&mut ui, "so nothing was committed");
    ui.leads("Show latest", "Back to files");
}

/// The app through a relay that can lose or hold replies.
fn relayed(server: Server) -> (Ui, crate::recovery::Relay) {
    let relay = crate::recovery::Relay::new(&server.url);
    let (url, token) = (relay.url.clone(), Zeroizing::new(server.token.clone()));
    let ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    (ui, relay)
}

/// GitHub took another commit than the one that was reviewed.
#[test]
fn a_pull_request_confirmed_later_still_says_the_branch_moved() {
    use crate::recovery::{HOLD_REPLY, PASS, RELEASE, reconnect};
    for late in [false, true] {
        let github = GitHub::new();
        let (mut ui, relay) = relayed(github.server());
        let (thread, _) = github.ready(&mut ui);
        compose(&mut ui);
        github.mode("moved");
        press(&mut ui, "Publish…");
        relay.set(HOLD_REPLY);
        press(&mut ui, "Publish");
        let start = Instant::now();
        while github.created() == 0 {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        relay.set(PASS);
        reconnect(&mut ui, &relay);
        show(&mut ui, &thread);
        view(&mut ui, View::Pulls);
        if late {
            relay.set(RELEASE);
        } else {
            press(&mut ui, "Retry same request");
        }
        ui.until("the answer", |app| app.unresolved.is_empty());
        ui.until_says("Published at a different commit");
        assert_eq!(github.created(), 1);
        assert_eq!(ui.app().features.changes.pulls.draft.title(), "");
    }
}

#[test]
fn a_restore_confirmed_later_closes_its_page() {
    use crate::recovery::{LOSE_REPLY, PASS};
    let (mut ui, relay) = relayed(Server::start());
    let project = ui.project("sample");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("src/main.rs"), "fn main() {}\n").unwrap();
    });
    show(&mut ui, &thread);
    press(&mut ui, "Restore src/main.rs");
    press(&mut ui, "Restore file…");
    relay.set(LOSE_REPLY);
    press(&mut ui, "Restore file");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    press(&mut ui, "Retry same request");
    ui.until("the page to close", |app| {
        app.unresolved.is_empty() && app.features.changes.turns.restore.is_none()
    });
    assert!(!ui.tree().contains("The checkout changed"));
}

/// A refusal is said wherever the person is by then.
#[test]
fn a_pull_request_refused_later_is_said_elsewhere() {
    use crate::recovery::{HOLD_REPLY, PASS, RELEASE};
    let github = GitHub::new();
    let (mut ui, relay) = relayed(github.server());
    github.ready(&mut ui);
    let made = ui.call(
        "thread.start",
        json!({"requestId": "other", "agent": "fake", "access": "none", "prompt": "hello"}),
    );
    let other = made["threadId"].as_str().unwrap().to_owned();
    sync(&mut ui);
    compose(&mut ui);
    github.mode("stale");
    press(&mut ui, "Publish…");
    relay.set(HOLD_REPLY);
    press(&mut ui, "Publish");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    ui.act(move |app| app.open_thread(other));
    ui.act(|app| app.notices.clear());
    relay.set(RELEASE);
    ui.until("the refusal", |app| {
        let mut notices = app.notices.iter();
        notices.any(|notice| {
            let text = &notice.text;
            text.starts_with("Publish “") && text.contains("GitHub has a different commit")
        })
    });
    relay.set(PASS);
    assert!(ui.app().unresolved.is_empty());
    assert_eq!(github.created(), 0);
}

#[test]
fn a_restore_refused_later_is_said_elsewhere() {
    use crate::recovery::{HOLD_REPLY, PASS, RELEASE};
    let (mut ui, relay) = relayed(Server::start());
    let project = ui.project("sample");
    let file = root(&ui, "sample").join("src/main.rs");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("src/main.rs"), "fn main() {}\n").unwrap();
    });
    show(&mut ui, &thread);
    press(&mut ui, "Restore src/main.rs");
    press(&mut ui, "Restore file…");
    fs::write(&file, "fn main() { mine() }\n").unwrap();
    relay.set(HOLD_REPLY);
    press(&mut ui, "Restore file");
    std::thread::sleep(std::time::Duration::from_millis(800));
    press(&mut ui, "Back to changes");
    ui.act(|app| app.notices.clear());
    relay.set(RELEASE);
    ui.until("the refusal", |app| {
        let mut notices = app.notices.iter();
        notices.any(|notice| notice.text.starts_with("Restore "))
    });
    relay.set(PASS);
    let kept = fs::read_to_string(&file).unwrap();
    assert_eq!(kept, "fn main() { mine() }\n");
}

#[test]
fn every_field_of_a_pull_request_is_in_sight_when_it_has_focus() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    compose(&mut ui);
    github.mode("ambiguous");
    press(&mut ui, "Publish…");
    press(&mut ui, "Publish");
    until_text(&mut ui, "Check GitHub before publishing again");
    for (width, height) in [(1240.0, 800.0), (900.0, 540.0), (760.0, 480.0)] {
        ui.resize(width, height);
        ui.act(|app| app.notices.clear());
        ui.tabs_in_sight();
    }
}

#[test]
fn reconnecting_goes_on_with_a_pull_request() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    compose(&mut ui);
    ui.rt().focus_by_role("textbox", "Title");
    ui.settle();
    ui.come_back();
    ui.until_focused("Title");
    ui.type_out("!");
    assert_eq!(ui.focused(), "Title");
    assert!(ui.shows("textbox", "Description"));
    assert!(ui.tree().contains("Say hello"), "{}", ui.tree());
}

#[test]
fn a_commit_confirmed_later_clears_its_message() {
    use crate::recovery::{LOSE_REPLY, PASS};
    let (mut ui, relay) = relayed(Server::start());
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "one\n").unwrap();
    git(&repo, &["add", "README.md"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "Only once");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ready(&mut ui);
    ui.until("the patch", |app| {
        let review = app.features.changes.tree.review.as_ref();
        review.is_some_and(|review| !review.busy())
    });
    relay.set(LOSE_REPLY);
    press(&mut ui, "Commit to main");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    press(&mut ui, "Retry same request");
    ui.until("the answer", |app| app.unresolved.is_empty());
    loaded(&mut ui);
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]), "2");
    assert!(ui.app().features.changes.tree.review.is_none());
    assert!(unsaved(&mut ui).is_empty(), "{:?}", unsaved(&mut ui));
    assert_eq!(ui.app().features.changes.tree.draft.message.text, "");
}

#[test]
fn a_branch_confirmed_later_closes_its_field() {
    use crate::recovery::{LOSE_REPLY, PASS};
    let (mut ui, relay) = relayed(Server::start());
    let project = ui.project("sample");
    let thread = edited(&ui, &project, |_| {});
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "New branch");
    ui.fill("New branch name", "feature/one");
    ready(&mut ui);
    relay.set(LOSE_REPLY);
    press(&mut ui, "Create");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    press(&mut ui, "Retry same request");
    ui.until("the answer", |app| app.unresolved.is_empty());
    loaded(&mut ui);
    assert!(unsaved(&mut ui).is_empty(), "{:?}", unsaved(&mut ui));
}

#[test]
fn retrying_a_commit_by_keyboard_leads_back_to_the_changes() {
    use crate::recovery::{LOSE_REPLY, PASS};
    let (mut ui, relay) = relayed(Server::start());
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "one\n").unwrap();
    git(&repo, &["add", "README.md"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "Only once");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ready(&mut ui);
    relay.set(LOSE_REPLY);
    press(&mut ui, "Commit to main");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    ui.space("button", "Retry same request");
    ui.until("the answer", |app| app.unresolved.is_empty());
    ui.until_focused("Refresh");
}

#[test]
fn a_lost_publication_keeps_focus_and_its_buttons_in_sight() {
    for (width, height) in [(900.0, 540.0), (760.0, 480.0)] {
        let github = GitHub::new();
        let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
        github.ready(&mut ui);
        ui.resize(width, height);
        compose(&mut ui);
        github.mode("ambiguous");
        ui.space("button", "Publish…");
        ui.space("button", "Publish");
        until_text(&mut ui, "1 pull request open from feature/one");
        ui.until_focused("Back to pull requests");
        ui.until_in_sight();
        ui.snap(&format!("changes-publish-lost-{width}"));
    }
}

/// A restart closes this form, and Tab still answers the first press.
#[test]
fn the_first_tab_after_a_form_closed_moves_focus() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "one\n").unwrap();
    git(&repo, &["add", "README.md"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    ui.until_shown("textbox", "Commit message");
    ui.rt().focus_by_role("textbox", "Commit message");
    ui.settle();
    ui.type_out("Fix the ");
    // Let the app act between frames, as its window does.
    ui.rt().poll = crate::shell::spec().poll;
    ui.moved();
    ui.until("the form to close", |app| {
        app.live && app.features.changes.tree.review.is_none()
    });
    for _ in 0..40 {
        ui.settle();
    }
    assert_eq!(ui.focused(), "");
    ui.key(rune::Key::Tab);
    ui.settle();
    ui.until_any_focus();
}

/// The server marks the last file it lists when it left others out.
#[test]
fn a_shortened_review_says_that_files_may_be_missing() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let thread = edited(&ui, &project, |at| {
        for n in 1..=8 {
            let line = format!("let value_{n} = \"some ordinary generated line of code\";\n");
            fs::write(at.join(format!("part{n}.rs")), line.repeat(1500)).unwrap();
        }
        fs::write(at.join("zz_last.rs"), "fn last() {}\n").unwrap();
    });
    show(&mut ui, &thread);
    until_text(&mut ui, "There may be more changed files");
    until_text(&mut ui, "The server stopped at part");
    assert!(!ui.tree().contains("zz_last"));
    ui.snap("changes-shortened");
    ui.audit();
}

#[test]
fn a_branch_name_the_server_cant_publish_is_named_early() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    let (_, repo) = github.ready(&mut ui);
    git(&repo, &["checkout", "-qb", "fix#12"]);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the branch", |app| {
        let status = app.features.changes.tree.status.as_ref();
        status.is_some_and(|status| status.branch.as_deref() == Some("fix#12"))
    });
    compose(&mut ui);
    until_text(&mut ui, "The server can’t publish a branch with this name.");
}

/// The server leaves these files out of the status without a flag.
#[test]
fn changes_to_private_names_are_never_denied() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    fs::create_dir_all(repo.join("src/auth")).unwrap();
    fs::write(repo.join("src/auth/login.rs"), "fn a() {}\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "auth"]);
    git(&repo, &["branch", "other"]);
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("src/auth/login.rs"), "fn b() {}\n").unwrap();
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ready(&mut ui);
    loaded(&mut ui);
    until_text(&mut ui, "Nothing listed here has changed");
    assert!(has(&mut ui, "Files with private names, such as .env"));
    ui.audit();
    ui.snap("changes-private");
    git(&repo, &["add", "."]);
    ui.act(|app| super::refresh(app, &Hint::Everything));
    until_text(
        &mut ui,
        "a file with a private name, such as .env, is staged",
    );
    // The same goes for a turn that changed nothing else.
    git(&repo, &["reset", "-q", "--hard"]);
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("src/auth/login.rs"), "fn c() {}\n").unwrap();
    });
    show(&mut ui, &thread);
    view(&mut ui, View::Conversation);
    until_text(&mut ui, "when only files with private names did");
}

#[test]
fn restore_doesnt_blame_the_file_for_what_was_staged() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("src/main.rs"), "fn main() {}\n").unwrap();
    });
    git(&repo, &["add", "src/main.rs"]);
    show(&mut ui, &thread);
    press(&mut ui, "Restore src/main.rs");
    until_text(&mut ui, "The checkout changed");
    assert!(has(&mut ui, "what’s staged or the current commit"));
}

#[test]
fn a_strangers_fork_never_counts_as_the_publication() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    compose(&mut ui);
    github.mode("fork");
    press(&mut ui, "Publish…");
    press(&mut ui, "Publish");
    until_text(&mut ui, "Check GitHub before publishing again");
    ui.hears("no open pull request from feature/one");
    assert!(!github.path("made").exists());
    assert!(!ui.shows("button", "See #9"));
    press(&mut ui, "Back to pull requests");
    press(&mut ui, "Show");
    until_text(&mut ui, "stranger/sample:feature/one");
    ui.audit();
}

/// The box names the branch that's checked out, so the list is that branch's.
#[test]
fn only_from_this_branch_follows_a_switch() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    let (_, repo) = github.ready(&mut ui);
    git(&repo, &["branch", "greeting"]);
    git(&repo, &["checkout", "-q", "greeting"]);
    view(&mut ui, View::Tree);
    ready(&mut ui);
    press(&mut ui, "Refresh");
    ui.until("greeting", |app| {
        let tree = &app.features.changes.tree;
        tree.ready() && tree.status.as_ref().unwrap().branch.as_deref() == Some("greeting")
    });
    view(&mut ui, View::Pulls);
    press(&mut ui, "Show");
    until_text(&mut ui, "Make the greeting friendlier");
    ui.press("checkbox", "Only from greeting");
    loaded(&mut ui);
    until_text(&mut ui, "Make the greeting friendlier");
    // Switch in the app, as a person does.
    ui.press("radio", "Working tree");
    ready(&mut ui);
    ui.press("combobox", "Branch");
    ui.press("option", "main");
    ui.until("the switch", |app| {
        app.notices.iter().any(|n| n.text == "Switched to main")
    });
    ready(&mut ui);
    ui.press("radio", "Pull requests");
    ui.until_says("Only from main");
    loaded(&mut ui);
    assert!(!ui.tree().contains("Make the greeting friendlier"));
}

/// Another program can take away the last branch that holds a commit.
#[test]
fn a_lost_branch_is_noticed_before_a_switch() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    let other = edited(&ui, &project, |_| {});
    git(&repo, &["checkout", "-q", "--detach"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "Work"]);
    git(&repo, &["branch", "keep"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ready(&mut ui);
    ui.until("the branches", |app| {
        app.features.changes.tree.knows("keep")
    });
    let before = ui.app().features.changes.tree.status.clone().unwrap().state;
    // Another program deletes the branch, then something in the project changes.
    git(&repo, &["branch", "-q", "-D", "keep"]);
    ui.call(
        "thread.update",
        json!({"requestId": id(), "threadId": other, "title": "Renamed"}),
    );
    ui.until("the new state", |app| {
        let tree = &app.features.changes.tree;
        tree.ready() && tree.status.as_ref().unwrap().state != before
    });
    ui.until("the branches again", |app| {
        !app.features.changes.tree.knows("keep")
    });
    ui.press("combobox", "Branch");
    ui.press("option", "main");
    ui.until("the question", |app| app.confirm.is_some());
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head);
}

#[test]
fn many_warnings_leave_room_for_the_diff() {
    let mut ui = Ui::start();
    let project = ui.project("shop");
    let thread = edited(&ui, &project, |root| {
        for n in 0..8 {
            let path = root.join(format!("a name\u{202e}that hides {n}.txt"));
            fs::write(&path, format!("{}\nlast line\n", "y".repeat(9000))).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    });
    show(&mut ui, &thread);
    until_text(&mut ui, "cut short");
    loaded(&mut ui);
    ui.resize(760.0, 480.0);
    ui.pause();
    let all = ui.rt().elements();
    let warnings = all.iter().find(|e| e.key.as_deref() == Some("cautions"));
    assert!(warnings.unwrap().rect[3] <= 84.5);
    ui.tab_reaches("Warnings");
    ui.key(rune::Key::End);
    ui.pause();
    assert!(ui.scrolled("cautions") > 0.0);
    ui.audit();
    ui.snap("changes-many-warnings");
}

fn tree() -> Value {
    json!({"kind": "newWorktree", "base": "HEAD"})
}

/// Git can fail halfway through deleting a folder. The server stops tracking
/// the worktree either way, so an empty list proves nothing.
#[test]
fn a_folder_still_on_disk_is_not_called_removed() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let (thread, at) = start(&ui, &project, tree());
    finish(&ui, &thread);
    show(&mut ui, &thread);
    view(&mut ui, View::Worktrees);
    fs::set_permissions(at.join("src"), fs::Permissions::from_mode(0o555)).unwrap();
    press(&mut ui, "Remove the worktree of wait");
    ui.until("the question", |app| app.confirm.is_some());
    press(&mut ui, "Remove worktree");
    ui.until("the answer", |app| {
        attempted(app, "worktree.remove") == 1 && !app.unresolved.is_empty()
    });
    ui.hold();
    let left = at.join("src/main.rs").exists();
    let said = texts(&mut ui).join("\n");
    fs::set_permissions(at.join("src"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(left, "the folder is still there");
    assert!(!said.contains("looks removed"), "{said}");
    assert!(said.contains("look for the folder"), "{said}");
}

#[test]
fn waiting_prompts_are_not_called_a_running_agent() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let (thread, _) = start(&ui, &project, tree());
    let turn = ui.call("thread.read", json!({"threadId": thread}))["thread"]["turnId"].clone();
    ui.call(
        "queue.add",
        json!({"requestId": id(), "threadId": thread, "turnId": turn, "prompt": "later"}),
    );
    finish(&ui, &thread);
    let queue = ui.call("queue.list", json!({"threadId": thread}));
    assert_eq!(queue["items"].as_array().unwrap().len(), 1, "{queue}");
    show(&mut ui, &thread);
    view(&mut ui, View::Worktrees);
    until_text(&mut ui, "In use");
    let status = ui.call("thread.read", json!({"threadId": thread}))["thread"]["status"].clone();
    assert_eq!(status, "cancelled", "nothing runs");
    assert!(!has(&mut ui, "An agent or terminal is running in it."));
}

#[test]
fn ignored_output_is_not_called_an_edit() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    fs::write(repo.join(".gitignore"), "out/\n").unwrap();
    git(&repo, &["add", ".gitignore"]);
    git(&repo, &["commit", "-qm", "Ignore"]);
    let (thread, at) = start(&ui, &project, tree());
    fs::create_dir(at.join("out")).unwrap();
    fs::write(at.join("out/log.txt"), "built\n").unwrap();
    finish(&ui, &thread);
    assert_eq!(git(&at, &["status", "--porcelain"]), "", "Git sees no edit");
    show(&mut ui, &thread);
    view(&mut ui, View::Worktrees);
    until_text(&mut ui, "Has changes");
    assert!(!has(
        &mut ui,
        "It has edits or commits made since it was created"
    ));
}

/// The details of a pull request stay about the repository it's in.
#[test]
fn refreshing_details_keeps_their_repository() {
    use crate::recovery::{LOSE_REPLY, PASS};
    let github = GitHub::new();
    let script = GH.replace(
        r#"repo = {"nameWithOwner": "example/sample", "id": "repo-id"}"#,
        r#"repo = {"nameWithOwner": v.get("owner", "example") + "/" + v.get("repo", "sample"), "id": "repo-id"}"#,
    );
    assert_ne!(script, GH);
    fs::write(github.path("gh"), script).unwrap();
    let (mut ui, relay) = relayed(github.server());
    github.ready(&mut ui);
    compose(&mut ui);
    press(&mut ui, "Publish…");
    relay.set(LOSE_REPLY);
    press(&mut ui, "Publish");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    // Look at another repository meanwhile.
    press(&mut ui, "Back to pull requests");
    ui.act(|app| {
        (app.features.changes.pulls).name_repository("example/other");
    });
    press(&mut ui, "Retry same request");
    ui.until("the answer", |app| app.unresolved.is_empty());
    ui.until_shown("heading", "Pull request #8");
    until_text(&mut ui, "example/sample · ");
    ui.hold();
    // Nobody pressed anything. The page read itself again.
    let said = texts(&mut ui).join("\n");
    assert!(!said.contains("different repository"), "{said}");
}

/// "Switch anyway" either switches or says that it didn't.
#[test]
fn switch_anyway_never_does_nothing_in_silence() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    let other = edited(&ui, &project, |_| {});
    git(&repo, &["checkout", "-q", "--detach"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "Work"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ready(&mut ui);
    ui.until("the branches", |app| {
        app.features.changes.tree.knows("main")
    });
    ui.press("combobox", "Branch");
    ui.press("option", "main");
    ui.until("the question", |app| app.confirm.is_some());
    // Someone gives the commit a branch while the question is open.
    git(&repo, &["branch", "keep"]);
    ui.call(
        "thread.update",
        json!({"requestId": id(), "threadId": other, "title": "Renamed"}),
    );
    ui.until("the new branch", |app| {
        app.features.changes.tree.knows("keep")
    });
    ui.act(|app| app.notices.clear());
    ui.said();
    press(&mut ui, "Switch anyway");
    until_text(&mut ui, "so nothing was switched");
    ui.hold();
    assert!(!try_git(&repo, &["symbolic-ref", "--short", "HEAD"]).0);
}

/// Ask to remove a worktree that was edited meanwhile, by keyboard.
#[test]
fn a_refused_removal_keeps_the_place() {
    let mut ui = Ui::start();
    ui.rt().poll = crate::shell::spec().poll;
    let project = ui.project("sample");
    let (thread, at) = start(
        &ui,
        &project,
        json!({"kind": "newWorktree", "base": "HEAD"}),
    );
    finish(&ui, &thread);
    show(&mut ui, &thread);
    view(&mut ui, View::Worktrees);
    until_text(&mut ui, "It’s safe to remove.");
    fs::write(at.join("new.txt"), "new\n").unwrap();
    ui.space("button", "Remove the worktree of wait");
    ui.until("the refusal", |app| {
        app.notices
            .iter()
            .any(|n| n.text.contains("Nothing was removed"))
    });
    until_text(&mut ui, "Has changes");
    ui.pause();
    assert_eq!(ui.focused(), "Refresh");
}

/// The worktrees and pull requests that were on screen when the server goes.
#[test]
fn lists_stay_offline() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    press(&mut ui, "Show");
    until_text(&mut ui, "Make the greeting friendlier");
    view(&mut ui, View::Worktrees);
    loaded(&mut ui);
    let before = has(&mut ui, "No worktrees");
    ui.server.stop();
    ui.until("the stream to drop", |app| {
        !app.live && app.stream_failure.is_some()
    });
    ui.act(|app| app.refresh(&Hint::Everything));
    for _ in 0..60 {
        ui.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
    ui.snap("worktrees-offline");
    let worktrees = (
        before,
        has(&mut ui, "No worktrees"),
        has(&mut ui, "reachable"),
    );
    view(&mut ui, View::Pulls);
    ui.act(|app| app.refresh(&Hint::Everything));
    for _ in 0..60 {
        ui.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
    ui.snap("pulls-offline");
    let pulls = (
        has(&mut ui, "Make the greeting friendlier"),
        has(&mut ui, "reachable"),
    );
    assert!(!worktrees.2 && !pulls.1);
}

/// Every button and field that isn't wholly inside the window.
fn outside(ui: &mut Ui, w: f64, h: f64) -> Vec<String> {
    fn go(node: &Value, w: f64, h: f64, scrolls: bool, out: &mut Vec<String>) {
        let states = node["states"].to_string();
        let scrolls = scrolls || states.contains("scroll");
        if matches!(
            node["role"].as_str(),
            Some("button" | "textbox" | "checkbox" | "combobox")
        ) {
            let at = |i: usize| node["bounds"][i].as_f64().unwrap_or(0.0);
            if at(0) + at(2) > w + 0.5 || at(1) + at(3) > h + 0.5 || at(1) < -0.5 {
                out.push(format!(
                    "{} {} {:?} scroller={scrolls}",
                    node["role"], node["name"], node["bounds"]
                ));
            }
        }
        for child in node["children"].as_array().into_iter().flatten() {
            go(child, w, h, scrolls, out);
        }
    }
    let tree: Value = serde_json::from_str(&ui.tree()).unwrap();
    let mut out = vec![];
    go(&tree, w, h, false, &mut out);
    out
}

/// Hidden characters in the message leave the commit allowed. Can it be reached?
#[test]
fn commit_with_hidden_characters_in_a_small_window() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    git(&repo, &["checkout", "-q", "--detach"]);
    fs::write(repo.join("README.md"), "# Sample\n\nBetter.\n").unwrap();
    git(&repo, &["add", "."]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ui.act(|app| app.inspector.set_width(crate::shell::PANEL_MIN));
    ui.resize(760.0, 480.0);
    ready(&mut ui);
    press(&mut ui, "Review and commit");
    until_text(&mut ui, "Write a commit message.");
    ui.fill("Author name", NAME);
    ui.fill("Author email", EMAIL);
    ui.fill("Commit message", "Improve\u{200b} the readme");
    ui.fill(
        "Commit message",
        "Improve\u{200b} the readme\n\n- one\n- two\n- three\n- four",
    );
    ui.pause();
    for height in [480.0, 540.0, 720.0] {
        ui.resize(760.0, height);
        ui.pause();
        ui.snap(&format!("commit-notes-{height}"));
        let out = outside(&mut ui, 760.0, height.into());
        assert!(out.is_empty(), "{height}: {out:#?}");
        let all = ui.rt().elements();
        let diff = all
            .iter()
            .find(|e| e.path.ends_with("review-body"))
            .unwrap();
        assert!(diff.rect[3] >= 70.0, "{height}: {:?}", diff.rect);
        assert!(enabled(&mut ui, "button", "Commit without a branch"));
    }
    ui.resize(760.0, 480.0);
    assert!(ui.tab_reaches("Before you commit"));
    ui.audit();
    // Even when it can't be committed any more.
    fs::write(repo.join("other.txt"), "x\n").unwrap();
    ui.act(|app| app.refresh(&Hint::Everything));
    until_text(&mut ui, "This isn’t the latest");
    ui.pause();
    let out = outside(&mut ui, 760.0, 480.0);
    let out: Vec<_> = out.iter().filter(|o| !o.contains("Show latest")).collect();
    assert!(out.is_empty(), "{out:#?}");
    // A long message scrolls inside its field.
    ui.act(|app| {
        app.features.changes.tree.draft.message = rune::TextEdit::new("Improve\u{200b} it")
    });
    ui.tabs_in_sight();
}

/// A rebase that stopped at a conflict isn't on a branch either.
#[test]
fn a_stopped_rebase_in_a_small_window() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    git(&repo, &["checkout", "-qb", "side"]);
    fs::write(repo.join("README.md"), "side\n").unwrap();
    git(&repo, &["commit", "-qam", "Side"]);
    git(&repo, &["checkout", "-q", "main"]);
    fs::write(repo.join("README.md"), "main\n").unwrap();
    git(&repo, &["commit", "-qam", "Main"]);
    git(&repo, &["checkout", "-q", "side"]);
    assert!(!try_git(&repo, &["rebase", "main"]).0);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ui.resize(760.0, 480.0);
    until_text(&mut ui, "Resolve the conflicts first");
    assert!(!has(&mut ui, "Not on a branch"));
    ui.snap("changes-rebase-small");
}

#[test]
fn a_shortened_turn_leaves_room_for_its_diff() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let thread = edited(&ui, &project, |at| {
        for n in 1..=8 {
            let line = format!("let value_{n} = \"some ordinary generated line of code\";\n");
            fs::write(at.join(format!("part{n}.rs")), line.repeat(1500)).unwrap();
        }
    });
    ui.resize(760.0, 480.0);
    show(&mut ui, &thread);
    until_text(&mut ui, "There may be more changed files");
    ui.pause();
    ui.snap("turn-small");
    let (mut w, mut found) = (0.0, vec![]);
    for e in ui.rt().elements() {
        if matches!(
            e.key.as_deref(),
            Some("turn-diff" | "turn-files" | "about" | "shortened")
        ) {
            found.push((e.key.clone().unwrap(), e.rect));
        }
        if e.key.as_deref() == Some("turn-diff") {
            w = e.rect[3].min(480.0 - e.rect[1]);
        }
    }
    assert!(w > 80.0, "{found:?}");
}

/// The form offers a commit only when the server would take the author.
#[test]
fn an_author_email_the_server_refuses_is_explained_first() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "one\n").unwrap();
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    press(&mut ui, "Stage README.md");
    press(&mut ui, "Review and commit");
    ui.fill("Commit message", "Words");
    ui.fill("Author name", NAME);
    ui.fill("Author email", "avery");
    ready(&mut ui);
    ui.settle();
    let offered = enabled(&mut ui, "button", "Commit to main");
    assert!(!offered, "the server refuses that email");
    assert!(ui.tree().contains("Enter a full email address"));
    ui.snap("commit-email");
}

#[test]
fn refreshing_a_pull_request_says_something() {
    let github = GitHub::new();
    let mut ui = Ui::with(github.server(), |server| Box::pin(server.owner()));
    github.ready(&mut ui);
    ui.space("button", "Show");
    ui.until_says("#7 ");
    ui.rt().focus_by_role("textbox", "GitHub repository");
    assert!(ui.tab_reaches("#7 "));
    ui.key(rune::Key::Text(" ".into()));
    ui.until_focused("Back to pull requests");
    ui.until_shown("button", "Refresh");
    loaded(&mut ui);
    ui.snap("pull");
    ui.said();
    ui.space("button", "Refresh");
    loaded(&mut ui);
    for _ in 0..200 {
        ui.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
    let said = ui.said();
    assert!(!said.is_empty());
}

#[test]
fn folding_the_file_list_keeps_focus() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let thread = edited(&ui, &project, |at| {
        for n in 1..=8 {
            fs::write(at.join(format!("part{n}.rs")), "let a = 1;\n").unwrap();
        }
    });
    show(&mut ui, &thread);
    until_text(&mut ui, "part3.rs");
    ui.resize(1240.0, 800.0);
    ui.pause();
    assert!(ui.tab_reaches("part3.rs"));
    ui.resize(1240.0, 600.0);
    for _ in 0..50 {
        ui.settle();
    }
    ui.pause();
    ui.snap("folded");
    assert!(!ui.focused().is_empty());
}

#[test]
fn a_note_above_keeps_focus_on_review() {
    let mut ui = Ui::start();
    ui.rt().poll = crate::shell::spec().poll;
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let thread = edited(&ui, &project, |_| {});
    fs::write(repo.join("README.md"), "# Sample\n\nBetter.\n").unwrap();
    git(&repo, &["add", "README.md"]);
    show(&mut ui, &thread);
    view(&mut ui, View::Tree);
    ready(&mut ui);
    ui.rt().focus_by_role("button", "Review and commit");
    ui.settle();
    git(&repo, &["checkout", "-q", "--detach"]);
    ui.act(|app| app.refresh(&Hint::Everything));
    until_text(&mut ui, "Not on a branch");
    ui.pause();
    assert_eq!(ui.focused(), "Review and commit");
}

/// “Show more” goes once a file's long lines are all shown.
#[test]
fn the_last_show_more_keeps_the_keyboard() {
    let mut ui = Ui::start();
    let project = ui.project("sample");
    let repo = root(&ui, "sample");
    let huge = format!("{}end", "x".repeat(50 * 1024));
    let thread = edited(&ui, &project, |at| {
        fs::write(at.join("long.js"), format!("short\n{huge}\n")).unwrap();
    });
    show(&mut ui, &thread);
    git(&repo, &["add", "."]);
    view(&mut ui, View::Tree);
    press(&mut ui, "Review and commit");
    until_text(&mut ui, "cut short in long.js");
    ui.space("button", "Show all of line 2 in long.js");
    ui.until_shown("button", "Show more");
    ui.space("button", "Show more");
    ui.pause();
    assert!(!ui.shows("button", "Show more"), "there is still more");
    ui.until_any_focus();
}
