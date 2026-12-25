//! Drive the Files panel against a real server and real files.

use super::{Checkout, doc::View};
use crate::{App, Pane, Route, shell, testing::Ui};
use lil_rune_core::{
    Api, Authority, Failure, Launch, Prepared, connect_direct, connect_managed, fresh_id, model,
    protocol::{
        Projects,
        methods::{self, Method},
    },
    testing::{LossyProxy, Server, binary},
};
use rune::{Key, KeyEvent, Mods};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// A window with the Files panel open on a new conversation in a project.
struct Desk {
    ui: Ui,
    project: String,
    thread: String,
    root: PathBuf,
}

impl std::ops::Deref for Desk {
    type Target = Ui;
    fn deref(&self) -> &Ui {
        &self.ui
    }
}

impl std::ops::DerefMut for Desk {
    fn deref_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
}

impl Desk {
    fn new() -> Self {
        Self::with(Ui::start(), "sample", |_| {})
    }

    fn with(ui: Ui, name: &str, prepare: impl FnOnce(&Path)) -> Self {
        let project = ui.project(name);
        let root = ui.server.dir.path().canonicalize().unwrap().join(name);
        prepare(&root);
        let mut desk = Self {
            ui,
            project,
            thread: String::new(),
            root,
        };
        desk.thread = desk.start(json!({}));
        let thread = desk.thread.clone();
        desk.finish(&thread);
        desk.show(&thread);
        desk
    }

    /// Wait until a conversation's turn has let go of the folder.
    fn finish(&mut self, thread: &str) -> Value {
        let start = Instant::now();
        loop {
            let view = self.ui.call("thread.read", json!({"threadId": thread}))["thread"].clone();
            if view["status"] == "completed" {
                return view;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{view}");
            self.wait(20);
        }
    }

    /// Start a conversation in the project. `extra` changes the request.
    fn start(&self, extra: Value) -> String {
        let mut input = json!({
            "requestId": fresh_id(), "projectId": self.project, "agent": "fake",
            "access": "none", "prompt": "hello",
        });
        for (key, value) in extra.as_object().unwrap() {
            input[key] = value.clone();
        }
        self.ui.call("thread.start", input)["threadId"]
            .as_str()
            .unwrap()
            .into()
    }

    /// The sidebar owns these lists. Load them here so this works without it.
    fn lists(&mut self) {
        let threads = self
            .ui
            .call("thread.list", json!({"includeArchived": true}));
        let threads: model::Threads = model::read(&threads).unwrap();
        let projects: Projects = model::read(&self.ui.call("project.list", json!({}))).unwrap();
        self.ui.act(|app| {
            app.shared.threads = threads.threads;
            app.shared.projects = projects.projects;
        });
    }

    fn show(&mut self, thread: &str) {
        self.lists();
        let thread = thread.to_owned();
        self.ui.act(|app| {
            app.open_thread(thread);
            app.show_pane(Pane::Files);
        });
    }

    fn wait(&mut self, millis: u64) {
        let until = Instant::now() + Duration::from_millis(millis);
        while Instant::now() < until {
            self.ui.settle();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// How often the app itself called a method, answered or not.
    fn calls(&mut self, method: &str) -> usize {
        let api = self.ui.app().api.clone().unwrap();
        api.log()
            .iter()
            .filter(|call| call.method == method)
            .count()
    }

    fn open(&mut self, name: &str) {
        self.ui.press("treeitem", name);
        self.ui.until("the file to open", |app| {
            app.features
                .files
                .doc
                .as_ref()
                .is_some_and(|doc| doc.view != View::Loading)
        });
    }

    /// Type at the start of the open file.
    fn type_text(&mut self, words: &str) {
        let name = format!("Contents of {}", doc(self.ui.app()).title());
        self.ui.act(|app| doc_mut(app).edit.set_selection(0, 0));
        self.ui.fill(&name, words);
    }

    /// Paste wherever the keyboard is now.
    fn paste(&mut self, words: &str) {
        self.ui.rt().paste(words);
        self.ui.settle();
    }

    fn save(&mut self) {
        self.ui.rt().key(KeyEvent {
            key: Key::Command('s'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        self.ui.settle();
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.root.join(path), text).unwrap();
    }

    fn disk(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }

    fn text(&mut self) -> String {
        doc(self.ui.app()).edit.text.clone()
    }

    fn shows_text(&mut self, words: &str) -> bool {
        self.ui.tree().contains(words)
    }

    #[track_caller]
    fn until_text(&mut self, words: &str) {
        let start = Instant::now();
        while !self.shows_text(words) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out waiting for “{words}”\n{:#?}",
                names(&self.ui.tree())
            );
            self.wait(20);
        }
    }
}

/// The words on screen, which is easier to read than the whole tree.
fn names(tree: &str) -> Vec<&str> {
    let parts = tree.split("\"name\":\"").skip(1);
    parts.filter_map(|part| part.split('"').next()).collect()
}

fn doc(app: &App) -> &super::doc::Doc {
    app.features.files.doc.as_ref().unwrap()
}

fn doc_mut(app: &mut App) -> &mut super::doc::Doc {
    app.features.files.doc.as_mut().unwrap()
}

#[test]
fn a_file_is_found_read_edited_and_saved() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        fs::create_dir_all(root.join("My notes/Übersicht")).unwrap();
        fs::write(root.join("My notes/Übersicht/日本 plan é.md"), "first\n").unwrap();
    });
    desk.until_shown("treeitem", "README.md");
    desk.audit();
    desk.snap("files-tree");
    desk.press("treeitem", "My notes");
    desk.press("treeitem", "Übersicht");
    desk.open("日本 plan é.md");
    assert_eq!(desk.text(), "first\n");
    desk.type_text("typed ");
    assert!(desk.shows_text("Edited"));
    desk.audit();
    desk.save();
    desk.until("the save", |app| !doc(app).dirty());
    assert_eq!(
        desk.disk("My notes/Übersicht/日本 plan é.md"),
        "typed first\n"
    );
    // The new version is known, so a second save works without a reload.
    desk.type_text("again ");
    desk.press("button", "Save");
    desk.until("the second save", |app| !doc(app).dirty());
    assert_eq!(
        desk.disk("My notes/Übersicht/日本 plan é.md"),
        "again typed first\n"
    );
    desk.until("the watch", |app| {
        let log = app.api.as_ref().unwrap().log();
        log.iter().any(|call| call.method == "file.watch")
    });
    desk.press("button", "Back to files");
    desk.fill("Search in files", "println");
    desk.press(
        "treeitem",
        "println!(\\\"hi\\\");".replace("\\\"", "\"").as_str(),
    );
    desk.until("the match", |app| {
        app.features.files.doc.is_some() && doc(app).view == View::Text
    });
    assert_eq!(doc(desk.app()).edit.selected(), "println");
    for method in super::METHODS {
        assert!(desk.sent(method), "{method} was never sent");
    }
}

#[test]
fn arrow_keys_walk_the_tree_and_return_opens_a_file() {
    let mut desk = Desk::new();
    desk.press("treeitem", "src");
    desk.until_shown("treeitem", "main.rs");
    let mut press = |key: Key| {
        desk.rt().key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        desk.settle();
    };
    press(Key::Down);
    press(Key::Enter);
    desk.until("the file", |app| {
        let files = &app.features.files;
        files.doc.as_ref().is_some_and(|doc| doc.view == View::Text)
    });
    assert_eq!(doc(desk.app()).path, "src/main.rs");
}

#[test]
fn an_outside_change_refreshes_a_clean_file() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.write("README.md", "from outside\n");
    desk.until("the new text", |app| doc(app).edit.text == "from outside\n");
    fs::remove_file(desk.root.join("README.md")).unwrap();
    desk.until_text("This file is gone");
    desk.write("README.md", "back\n");
    desk.until("it to return", |app| doc(app).edit.text == "back\n");
}

#[test]
fn an_outside_change_never_replaces_edits() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    desk.write("README.md", "theirs\n");
    desk.until_text("Changed on disk");
    assert!(desk.text().starts_with("mine # Sample"));
    // The warning doesn't interrupt typing.
    desk.paste("and ");
    assert!(desk.text().starts_with("mine and # Sample"));
    desk.audit();
    desk.snap("files-conflict");
    // Saving shows the difference instead of overwriting.
    desk.save();
    desk.until_shown("button", "Save my version");
    desk.until("the diff", |app| doc(app).compare.as_ref().unwrap().ready);
    assert_eq!(desk.disk("README.md"), "theirs\n");
    assert_eq!(desk.calls("file.write"), 0);
    desk.audit();
    desk.snap("files-compare");
    desk.press("button", "Keep editing");
    assert!(desk.text().starts_with("mine"));
    desk.press("button", "Compare");
    desk.until("the diff again", |app| {
        doc(app).compare.as_ref().unwrap().ready
    });
    desk.press("button", "Save my version");
    desk.until("the reviewed save", |app| !doc(app).dirty());
    assert!(desk.disk("README.md").starts_with("mine and # Sample"));
}

#[test]
fn a_save_the_server_finds_stale_keeps_the_edits() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    // Keep the watch from noticing first, so the server has to refuse.
    desk.act(super::doc::unwatch);
    desk.write("README.md", "theirs\n");
    desk.save();
    desk.until_text("Changed on disk");
    assert_eq!(desk.disk("README.md"), "theirs\n");
    assert!(desk.text().starts_with("mine"));
    let log = desk.app().api.as_ref().unwrap().log();
    let refused = |call: &lil_rune_core::Call| {
        call.method == "file.write" && call.failure.as_ref().is_some_and(|f| f.is("file_changed"))
    };
    assert!(log.iter().any(refused));
    desk.press("button", "Use disk version");
    desk.press("button", "Discard edits");
    desk.until("the disk text", |app| doc(app).edit.text == "theirs\n");
    assert!(!doc(desk.app()).dirty());
}

#[test]
fn a_file_deleted_while_editing_keeps_the_text() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    fs::remove_file(desk.root.join("README.md")).unwrap();
    desk.until_text("Deleted on disk");
    assert!(desk.text().starts_with("mine"));
    desk.save();
    desk.wait(100);
    assert!(!desk.root.join("README.md").exists());
    assert_eq!(desk.calls("file.write"), 0);
    desk.audit();
    desk.press("button", "Copy my text");
    assert_eq!(desk.app().notices[0].text, "Copied your text");
    desk.snap("files-deleted");
}

#[test]
fn a_busy_folder_keeps_the_edits_for_later() {
    let mut desk = Desk::new();
    let running = desk.start(json!({"access": "read", "prompt": "wait"}));
    desk.open("README.md");
    desk.type_text("mine ");
    desk.save();
    desk.until_text("The folder is in use");
    assert!(desk.disk("README.md").starts_with("# Sample"));
    desk.snap("files-busy");
    let turn = desk.call("thread.read", json!({"threadId": running}))["thread"]["turnId"].clone();
    desk.call(
        "turn.cancel",
        json!({"requestId": fresh_id(), "threadId": running, "turnId": turn}),
    );
    let start = Instant::now();
    while doc(desk.app()).dirty() {
        assert!(start.elapsed() < Duration::from_secs(10), "{}", desk.tree());
        desk.save();
        desk.wait(100);
    }
    assert!(desk.disk("README.md").starts_with("mine"));
}

#[test]
fn an_unconfirmed_save_blocks_the_next_one_until_checked() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    let mut desk = Desk::with(ui, "sample", |_| {});
    desk.open("README.md");
    desk.type_text("mine ");
    proxy.lose_replies(true);
    desk.save();
    desk.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    desk.until_text("This save wasn’t confirmed");
    // The save did reach the disk. Say so only after reading it again.
    assert!(
        !desk.shows_text("doesn’t have your edits"),
        "{}",
        desk.tree()
    );
    desk.until_text("The file on disk matches your text");
    assert!(desk.disk("README.md").starts_with("mine"));
    desk.type_text("more ");
    let sent = desk.calls("file.write");
    desk.save();
    desk.wait(100);
    assert_eq!(desk.calls("file.write"), sent, "saved before the check");
    desk.audit();
    desk.snap("files-unconfirmed");
    // Opening it again must not forget the unchecked save.
    desk.press("button", "Back to files");
    desk.press("button", "Discard edits");
    desk.until("the stream", |app| app.live);
    desk.open("README.md");
    desk.until_text("This save wasn’t confirmed");
    desk.press("button", "I checked both files");
    desk.until("the check", |app| app.unresolved.is_empty());
    desk.type_text("later ");
    desk.save();
    desk.until("a new save", |app| !doc(app).dirty());
    assert!(desk.disk("README.md").starts_with("later mine"));
}

#[test]
fn a_recovery_copy_must_be_checked_before_saving_again() {
    // The server only reports this after losing a race inside one system
    // call, so the reply is supplied here. Everything after it is real.
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    desk.act(|app| {
        let checkout: Checkout = app.features.files.checkout.clone().unwrap();
        let id = fresh_id();
        let input = lil_rune_core::protocol::WriteFile {
            request_id: id.clone(),
            project_id: checkout.project.clone(),
            thread_id: None,
            path: "README.md".into(),
            version: "x".into(),
            text: "mine".into(),
        };
        let method = lil_rune_core::protocol::methods::FILE_WRITE;
        let authority = lil_rune_core::Authority::of(method, Some(&checkout.project));
        app.unresolved.push(crate::app::Unresolved {
            item: lil_rune_core::Prepared::new(method, &input, authority, "Save README.md")
                .unwrap(),
            failure: None,
            retrying: false,
        });
        let mount = doc(app).mount;
        let failure = Failure::Rejected {
            status: 409,
            code: "file_recovery".into(),
            message: "Concurrent save. Inspect the file and hidden .lil-code backup".into(),
        };
        super::doc::saved(app, &checkout, mount, "mine".into(), id, Err(failure));
    });
    desk.until_text(".lil-code-");
    desk.save();
    desk.wait(100);
    assert_eq!(desk.calls("file.write"), 0);
    desk.press("button", "I checked both files");
    desk.until("the check", |app| app.unresolved.is_empty());
    desk.save();
    desk.until("the save", |app| !doc(app).dirty());
    assert!(desk.disk("README.md").starts_with("mine"));
}

#[test]
fn leaving_unsaved_edits_asks_first() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    desk.press("button", "Back to files");
    desk.press("button", "Cancel");
    assert!(desk.text().starts_with("mine"));
    // Another conversation can't ask, so the edits wait with their folder.
    let other = desk.ui.project("other");
    let id = desk.start(json!({"projectId": other}));
    desk.show(&id);
    desk.until_shown("treeitem", "README.md");
    assert!(desk.app().features.files.doc.is_none());
    assert_eq!(super::unsaved(desk.app()), ["unsaved edits to README.md"]);
    let first = desk.thread.clone();
    desk.show(&first);
    assert!(desk.text().starts_with("mine"));
    desk.press("button", "Discard edits");
    desk.press("button", "Cancel");
    desk.press("button", "Back to files");
    desk.press("button", "Discard edits");
    desk.until_shown("treeitem", "README.md");
    assert!(super::unsaved(desk.app()).is_empty());
}

#[test]
fn quitting_names_the_edits_it_would_lose() {
    let mut desk = Desk::new();
    desk.act(|app| assert!(shell::may_quit(app)));
    desk.open("README.md");
    desk.type_text("mine ");
    desk.act(|app| assert!(!shell::may_quit(app)));
    assert!(desk.tree().contains("lose unsaved edits to README.md"));
    desk.snap("files-quit");
    desk.press("button", "Cancel");
    assert!(!desk.app().quitting);
    assert!(desk.text().starts_with("mine"));
    desk.act(|app| assert!(!shell::may_quit(app)));
    desk.press("button", "Quit without saving");
    assert!(desk.app().quitting);
}

#[test]
fn the_watch_is_paced_and_stops_when_nobody_looks() {
    let mut desk = Desk::new();
    desk.press("treeitem", "src");
    desk.open("README.md");
    desk.wait(4500);
    let polls = desk.calls("file.watch");
    assert!((1..=4).contains(&polls), "{polls} polls in 4.5 seconds");
    // A closed panel.
    desk.press("button", "Hide panel");
    desk.wait(300);
    let polls = desk.calls("file.watch");
    desk.wait(2600);
    assert_eq!(desk.calls("file.watch"), polls);
    assert!(!desk.app().features.files.reads.watching());
    // Changes made meanwhile are found when it opens again.
    desk.write("README.md", "while closed\n");
    desk.press("button", "Show panel");
    desk.until("the new text", |app| doc(app).edit.text == "while closed\n");
    // Another panel.
    desk.act(|app| app.show_pane(Pane::Changes));
    assert!(!desk.app().features.files.reads.watching());
    desk.act(|app| app.show_pane(Pane::Files));
    desk.wait(100);
    assert!(desk.app().features.files.reads.watching());
    // No file.
    desk.press("button", "Back to files");
    assert!(!desk.app().features.files.reads.watching());
    // No server.
    desk.open("README.md");
    desk.ui.server.stop();
    desk.until("the stream to drop", |app| !app.live);
    desk.wait(2300);
    assert!(!desk.app().features.files.reads.watching());
    desk.act(App::disconnect);
    assert!(desk.app().features.files.doc.is_none());
}

#[test]
fn searching_waits_for_a_pause_and_shows_only_the_newest_answer() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        for n in 0..150 {
            fs::write(root.join(format!("n{n}.txt")), "needle in here\n").unwrap();
        }
    });
    desk.until_shown("treeitem", "n0.txt");
    for part in ["nee", "dle", " in"] {
        desk.fill("Search in files", part);
    }
    desk.until("results", |app| app.features.files.search.found.is_some());
    assert_eq!(desk.calls("file.search"), 1);
    let found = desk.app().features.files.search.found.as_ref().unwrap();
    assert_eq!((found.query.as_str(), found.count), ("needle in", 100));
    assert!(found.truncated && desk.shows_text("There may be more"));
    desk.audit();
    desk.snap("files-search");
    desk.press("button", "Clear");
    assert!(desk.shows("treeitem", "n0.txt"));
    desk.fill("Search in files", "needle in");
    // The field keeps the keyboard while results come and go.
    desk.paste("side");
    assert_eq!(desk.app().features.files.search.edit.text, "needle inside");
    desk.act(|app| {
        app.features.files.search.edit.replace_text("needle in");
        super::search::edited(app);
    });
    desk.until("the first answer again", |app| {
        app.features.files.search.found.is_some() && !app.features.files.search.busy()
    });
    // An answer to an older question never lands on a newer one.
    desk.act(|app| {
        super::search::run(app);
        let edit = &mut app.features.files.search.edit;
        edit.replace_text("Needle");
        super::search::edited(app);
    });
    desk.until("the new answer", |app| {
        let found = app.features.files.search.found.as_ref();
        found.is_some_and(|found| found.query != "needle in")
    });
    assert!(desk.shows_text("No matches"));
    let before = desk.calls("file.search");
    desk.act(|app| {
        app.features.files.search.edit.replace_text("é".repeat(129));
        super::search::edited(app);
    });
    desk.wait(400);
    assert_eq!(desk.calls("file.search"), before);
    assert!(desk.shows_text("up to 256 bytes"));
}

#[test]
fn a_match_far_down_a_file_scrolls_into_view() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        let mut text = "short\n".repeat(400);
        text += &format!("{}é needle here\n", "long ".repeat(60));
        text += &"short\n".repeat(400);
        fs::write(root.join("far.txt"), text).unwrap();
    });
    desk.fill("Search in files", "needle");
    desk.until("results", |app| app.features.files.search.found.is_some());
    let id = desk
        .app()
        .features
        .files
        .search
        .hits
        .visible_id(1)
        .unwrap()
        .to_owned();
    assert_eq!(id, "far.txt//401");
    desk.act(|app| super::search::pressed(app, &id));
    desk.until("the file", |app| {
        app.features.files.doc.is_some() && doc(app).view == View::Text
    });
    assert_eq!(doc(desk.app()).edit.selected(), "needle");
    desk.snap("files-match");
}

#[test]
fn large_and_deep_folders_stay_usable() {
    let deep = (1..=16).map(|n| format!("d{n}")).collect::<Vec<_>>();
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        fs::create_dir_all(root.join("many")).unwrap();
        for n in 0..620 {
            fs::write(root.join(format!("many/f{n}.txt")), "").unwrap();
        }
        fs::create_dir_all(root.join(deep.join("/"))).unwrap();
        fs::write(root.join(deep.join("/")).join("past.txt"), "").unwrap();
        fs::create_dir(root.join("bare")).unwrap();
    });
    let rows = |app: &App| {
        let tree = &app.features.files.browse.tree;
        tree.children(Some("many")).count()
    };
    desk.press("treeitem", "bare");
    desk.until_shown("treeitem", "Nothing to show");
    desk.press("treeitem", "many");
    desk.until("the first items", |app| rows(app) == 201);
    desk.act(|app| super::browse::pressed(app, "many//more"));
    desk.until("the most items", |app| rows(app) == 501);
    assert!(desk.app().features.files.browse.tree.contains("many//cut"));
    desk.press("treeitem", "many");
    for name in &deep {
        desk.press("treeitem", name);
    }
    desk.until("the depth limit", |app| {
        let id = format!("{}//cut", deep.join("/"));
        app.features.files.browse.tree.contains(&id)
    });
    desk.audit();
    desk.snap("files-deep");
}

#[test]
fn files_that_cannot_be_shown_say_why() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        fs::write(root.join("big.log"), "x".repeat(256 * 1024 + 1)).unwrap();
        fs::write(root.join("data.bin"), [0, 1, 2]).unwrap();
        fs::write(root.join("photo.png"), [0x89, b'P', b'N', b'G', 0]).unwrap();
        fs::write(root.join("gone.txt"), "x").unwrap();
    });
    desk.until_shown("treeitem", "big.log");
    fs::remove_file(desk.root.join("gone.txt")).unwrap();
    for (name, words) in [
        ("big.log", "Too large to open"),
        ("data.bin", "Not a text file"),
        ("photo.png", "No image preview"),
        ("gone.txt", "This file is gone"),
    ] {
        // Not through its row: the listing may drop a deleted file first.
        if name == "gone.txt" {
            desk.act(|app| super::doc::open(app, name.into(), Some(1), None));
        } else {
            desk.open(name);
        }
        desk.until_text(words);
        desk.audit();
        desk.snap(&format!("files-{}", name.replace('.', "-")));
        desk.press("button", "Back to files");
    }
}

#[test]
fn the_largest_file_opens_and_edits_without_stalling() {
    let line = "    let value = compute(\"text\", 42); // comment\n";
    let text = line.repeat(256 * 1024 / line.len() - 1);
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        fs::write(root.join("large.rs"), &text).unwrap();
    });
    desk.open("large.rs");
    assert_eq!(desk.text().len(), text.len());
    let start = Instant::now();
    for _ in 0..30 {
        desk.rt().frame(1.0 / 60.0);
    }
    let idle = start.elapsed() / 30;
    let start = Instant::now();
    desk.type_text("a");
    let typed = start.elapsed();
    eprintln!("frame {idle:?}, keystroke and layout {typed:?}");
    assert!(idle < Duration::from_millis(100), "{idle:?} a frame");
    assert!(typed < Duration::from_secs(2), "{typed:?} to type");
    desk.save();
    desk.until("the save", |app| !doc(app).dirty());
    assert_eq!(desk.disk("large.rs").len(), text.len() + 1);
    desk.act(|app| doc_mut(app).edit.replace_text("x".repeat(256 * 1024 + 1)));
    let sent = desk.calls("file.write");
    desk.press("button", "Save");
    desk.until_text("up to 256 KiB");
    assert_eq!(desk.calls("file.write"), sent);
}

#[test]
fn line_endings_survive_an_edit() {
    let mut desk = Desk::new();
    desk.write("README.md", "one\r\ntwo\r\n");
    desk.open("README.md");
    assert_eq!(desk.text(), "one\ntwo\n");
    desk.type_text("zero\n");
    desk.save();
    desk.until("the save", |app| !doc(app).dirty());
    assert_eq!(desk.disk("README.md"), "zero\r\none\r\ntwo\r\n");
}

#[test]
fn a_reading_token_shows_files_without_offering_to_save() {
    let mut desk = scoped(&["read", "fileRead"]);
    desk.open("README.md");
    assert!(desk.shows_text("Read only"));
    assert!(!desk.shows("button", "Save"));
    let before = desk.text();
    let name = "Contents of README.md";
    desk.until_shown("textbox", name);
    desk.rt().focus_by_role("textbox", name);
    desk.paste("nope");
    desk.save();
    assert_eq!(desk.text(), before);
    assert_eq!(desk.calls("file.write"), 0);
    desk.audit();
    desk.snap("files-read-only");
}

#[test]
fn a_token_without_files_is_told_what_it_needs() {
    let mut desk = scoped(&["read"]);
    desk.until_text("No file access");
    assert!(desk.shows_text("may read files"));
    assert_eq!(desk.calls("file.list"), 0);
    desk.audit();
    desk.snap("files-no-access");
}

/// A window whose token is limited to one project.
fn scoped(scopes: &'static [&'static str]) -> Desk {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let project = net.block_on(server.project("sample"));
    let root = server.dir.path().canonicalize().unwrap().join("sample");
    let id = project.clone();
    let ui = Ui::with(server, move |server| {
        Box::pin(async move { server.scoped(scopes, Some(&id)).await })
    });
    let mut desk = Desk {
        ui,
        project,
        thread: String::new(),
        root,
    };
    desk.thread = desk.start(json!({}));
    let thread = desk.thread.clone();
    desk.show(&thread);
    desk
}

#[test]
fn an_untrusted_project_explains_trust_and_opens_once_trusted() {
    let mut desk = Desk::new();
    desk.open("README.md");
    let bind = |desk: &Desk, trusted: bool| {
        desk.call(
            "project.bind",
            json!({"requestId": fresh_id(), "projectId": desk.project, "path": desk.root, "trusted": trusted}),
        );
    };
    bind(&desk, false);
    // Before the project list catches up, the server's refusal says it too.
    desk.act(super::doc::close);
    desk.act(super::reload);
    desk.until_text("isn’t trusted");
    desk.lists();
    desk.until_text("isn’t trusted");
    desk.audit();
    desk.snap("files-untrusted");
    bind(&desk, true);
    desk.lists();
    desk.until_shown("treeitem", "README.md");
    bind(&desk, false);
    desk.lists();
    desk.press("button", "Project settings");
    assert!(matches!(desk.app().route, Route::Settings(_)));
}

#[test]
fn a_worktree_conversation_edits_its_own_files() {
    let mut desk = Desk::new();
    let id = desk.start(json!({
        "access": "read", "location": {"kind": "newWorktree", "base": "HEAD"},
    }));
    let path = PathBuf::from(desk.finish(&id)["path"].as_str().unwrap());
    desk.show(&id);
    desk.open("README.md");
    desk.type_text("worktree ");
    desk.save();
    desk.until("the save", |app| !doc(app).dirty());
    assert!(
        fs::read_to_string(path.join("README.md"))
            .unwrap()
            .starts_with("worktree")
    );
    assert!(desk.disk("README.md").starts_with("# Sample"));
    desk.press("button", "Back to files");
    assert!(desk.shows_text("this conversation’s worktree"));
}

#[test]
fn a_revoked_token_stops_the_panel_until_the_person_continues() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    // A managed connection gets this for one project. A direct one loses
    // everything, which the app handles, so only the panel's part is here.
    desk.act(|app| {
        let failure = Failure::Rejected {
            status: 401,
            code: "unauthorized".into(),
            message: "This token isn’t valid".into(),
        };
        assert!(super::halt(app, &failure));
    });
    assert!(desk.shows_text("File access ended"));
    assert!(desk.text().starts_with("mine"));
    let counts =
        |desk: &mut Desk| ["file.list", "file.watch", "file.read"].map(|method| desk.calls(method));
    let before = counts(&mut desk);
    desk.act(|app| super::refresh(app, &crate::Hint::Everything));
    desk.wait(2600);
    assert_eq!(counts(&mut desk), before);
    desk.audit();
    desk.snap("files-ended");
    desk.press("button", "Continue");
    desk.until("the watch", |app| app.features.files.reads.watching());
    assert!(desk.text().starts_with("mine"));
}

/// The app on its own managed server, set up by pressing what a person would.
struct Mac {
    ui: Ui,
    api: Arc<Api>,
    other: Arc<Api>,
    project: String,
    root: PathBuf,
}

impl Mac {
    fn new() -> Self {
        let mut ui = Ui::unconnected(Server::start());
        ui.press("button", "Use this Mac");
        ui.until_shown("button", "Choose program…");
        ui.press("button", "Choose program…");
        let program = binary().canonicalize().unwrap();
        ui.rt().resolve_file_dialog(Some(program)).unwrap();
        ui.until_shown("label", "Not running");
        ui.press("button", "Start server");
        ui.until("the managed server", |app| app.live);
        let api = ui.app().api.clone().unwrap();
        let root = ui.server.repository("sample");
        let elsewhere = ui.server.dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let profile = api.profile().unwrap().clone();
        let join = connect_managed(profile, Launch::default(), &elsewhere, 1000);
        let other = ui.tokio.block_on(join).unwrap();
        let mut mac = Self {
            ui,
            api,
            other,
            project: String::new(),
            root,
        };
        let made = mac.owner(
            methods::PROJECT_REGISTER,
            json!({"path": mac.root, "name": "sample", "trusted": true}),
        );
        mac.project = made["projectId"].as_str().unwrap().into();
        mac
    }

    /// Do something as the owner from outside the app, as another program
    /// would. The app's own connection learns of it only from the server.
    fn owner<I: Serialize + DeserializeOwned, O>(
        &self,
        method: Method<I, O>,
        input: Value,
    ) -> Value {
        let mut input = input;
        input["requestId"] = json!(fresh_id());
        let input: I = serde_json::from_value(input).unwrap();
        let item = Prepared::new(method, &input, Authority::Owner, "Arrange").unwrap();
        let sent = self.ui.tokio.block_on(self.other.send(&item));
        sent.unwrap_or_else(|failure| panic!("{}: {failure}", item.method))
    }

    /// Start a conversation and open its files from the sidebar's lists.
    fn open_files(&mut self) -> String {
        let made = self.owner(
            methods::THREAD_START,
            json!({"projectId": self.project, "agent": "fake",
                "access": "none", "prompt": "hello"}),
        );
        let id = made["threadId"].as_str().unwrap().to_owned();
        // The project can't change while its turn runs.
        let thread = id.clone();
        self.ui.until("the end of the turn", move |app| {
            let mut all = app.shared.threads.iter();
            all.any(|t| t.thread_id == thread && t.status.activity() == model::Activity::Finished)
        });
        self.return_to(&id);
        id
    }

    fn return_to(&mut self, id: &str) {
        let (thread, project) = (id.to_owned(), self.project.clone());
        self.ui.until("the lists", move |app| {
            app.project(&project).is_some()
                && app.shared.threads.iter().any(|t| t.thread_id == thread)
        });
        let id = id.to_owned();
        self.ui.act(|app| {
            app.open_thread(id);
            app.show_pane(Pane::Files);
        });
    }

    fn edit(&mut self, words: &str) {
        self.ui.press("treeitem", "README.md");
        self.ui.until_shown("textbox", "Contents of README.md");
        self.ui.act(|app| doc_mut(app).edit.set_selection(0, 0));
        self.ui.fill("Contents of README.md", words);
    }

    /// End the app's access, then renew it from the setup screen.
    fn revoke_and_renew(&mut self, meanwhile: impl FnOnce(&mut Self)) {
        let own = self.api.grant.as_ref().unwrap().client_id.clone();
        self.owner(methods::CLIENT_REVOKE, json!({"clientId": own}));
        self.ui.until("the end of access", |app| app.revoked);
        meanwhile(self);
        self.ui.press("button", "Renew access…");
        self.ui.press("button", "Renew access");
        self.ui.until("new access", |app| app.live);
        self.api = self.ui.app().api.clone().unwrap();
    }

    fn disk(&self) -> String {
        fs::read_to_string(self.root.join("README.md")).unwrap()
    }
}

impl Drop for Mac {
    /// It outlives the app by design, so a failed test would leave it running.
    fn drop(&mut self) {
        let (profile, endpoint) = (
            self.api.profile().unwrap().clone(),
            self.api.endpoint().unwrap().clone(),
        );
        self.ui
            .tokio
            .block_on(async move { profile.stop(&endpoint).await })
            .ok();
    }
}

#[test]
fn edits_survive_lost_access_and_save_after_it_is_renewed() {
    let mut mac = Mac::new();
    let thread = mac.open_files();
    mac.edit("mine ");
    mac.revoke_and_renew(|mac| {
        let files = &mac.ui.app().features.files;
        // Only the edited file stays. Nothing else loaded does.
        assert!(files.doc.is_none() && files.checkout.is_none());
        assert!(files.browse.untouched() && files.parked.len() == 1);
        assert_eq!(super::unsaved(mac.ui.app()), ["unsaved edits to README.md"]);
        assert!(!mac.ui.tree().contains("mine"));
    });
    mac.return_to(&thread);
    assert!(doc(mac.ui.app()).edit.text.starts_with("mine # Sample"));
    assert_eq!(mac.disk(), "# Sample\n\nHello.\n");
    mac.ui.press("button", "Save");
    mac.ui.until("the save", |app| !doc(app).dirty());
    assert!(mac.disk().starts_with("mine # Sample"));
    assert!(super::unsaved(mac.ui.app()).is_empty());
}

#[test]
fn a_file_changed_while_access_was_lost_shows_the_conflict() {
    let mut mac = Mac::new();
    let thread = mac.open_files();
    mac.edit("mine ");
    mac.revoke_and_renew(|mac| fs::write(mac.root.join("README.md"), "theirs\n").unwrap());
    mac.return_to(&thread);
    mac.ui.until("the conflict", |app| {
        matches!(doc(app).disk, Some(super::doc::Disk::Changed { .. }))
    });
    assert!(mac.ui.tree().contains("Changed on disk"));
    mac.ui.press("button", "Save");
    mac.ui.until_shown("button", "Save my version");
    assert_eq!(mac.disk(), "theirs\n");
    mac.ui.until("the diff", |app| {
        doc(app).compare.as_ref().is_some_and(|c| c.ready)
    });
    mac.ui.press("button", "Save my version");
    mac.ui.until("the save", |app| !doc(app).dirty());
    assert!(mac.disk().starts_with("mine # Sample"));
}

#[test]
fn continue_gets_new_project_tokens() {
    let mut mac = Mac::new();
    mac.open_files();
    mac.edit("mine ");
    // Someone else changes the project's trust, which deletes its tokens.
    for trusted in [false, true] {
        mac.owner(
            methods::PROJECT_BIND,
            json!({"projectId": mac.project, "path": mac.root,
                "trusted": trusted}),
        );
    }
    let ended = "File access ended";
    mac.ui
        .until(ended, |app| app.features.files.halted.is_some());
    assert!(mac.ui.tree().contains(ended));
    mac.ui
        .until("the trusted project", |app| app.shared.projects[0].trusted);
    mac.ui.press("button", "Continue");
    mac.ui.until("the files again", |app| {
        app.features.files.halted.is_none() && app.features.files.reads.watching()
    });
    // Long enough for a refused request to say so.
    let until = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < until {
        mac.ui.settle();
        assert!(mac.ui.app().features.files.halted.is_none());
    }
    mac.ui.press("button", "Save");
    mac.ui.until("the save", |app| !doc(app).dirty());
    assert!(mac.disk().starts_with("mine # Sample"));
}

#[test]
fn edits_wait_by_checkout_and_only_for_the_same_server() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("first ");
    // Another project's file has the same path.
    let other = desk.ui.project("other");
    let id = desk.start(json!({"projectId": other}));
    desk.show(&id);
    desk.open("README.md");
    desk.type_text("second ");
    let first = desk.thread.clone();
    let again = |desk: &mut Desk| {
        let api = desk.tokio.block_on(desk.server.owner()).unwrap();
        desk.act(move |app| app.connected(api));
        desk.until("the stream", |app| app.live);
    };
    desk.act(App::disconnect);
    assert_eq!(
        super::edited(desk.app()),
        ["README.md", "README.md"],
        "both files"
    );
    again(&mut desk);
    desk.show(&first);
    assert!(desk.text().starts_with("first # Sample"));
    desk.show(&id);
    assert!(desk.text().starts_with("second # Sample"));
    // A file without edits is only loaded data.
    let third = desk.ui.project("third");
    let third = desk.start(json!({"projectId": third}));
    desk.show(&third);
    desk.open("README.md");
    desk.act(App::disconnect);
    assert_eq!(super::edited(desk.app()).len(), 2);
    assert_eq!(desk.app().features.files.parked.len(), 2);
    // Another server never sees them.
    let stranger = Server::start();
    let api = desk.tokio.block_on(stranger.owner()).unwrap();
    desk.act(move |app| app.connected(api));
    assert!(desk.app().features.files.parked.is_empty());
    assert!(super::unsaved(desk.app()).is_empty());
}

#[test]
fn an_unconfirmed_save_stays_unconfirmed_after_reconnecting() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    let mut desk = Desk::with(ui, "sample", |_| {});
    desk.open("README.md");
    desk.type_text("mine ");
    proxy.lose_replies(true);
    desk.save();
    desk.until("the lost reply", |app| app.unresolved.len() == 1);
    desk.type_text("more ");
    // A new token has its own recovery list, which can't know about the save.
    let project = desk.project.clone();
    let scopes = &["read", "fileRead", "fileWrite"];
    let api = desk
        .tokio
        .block_on(desk.server.scoped(scopes, Some(&project)))
        .unwrap();
    desk.act(move |app| app.connected(api));
    desk.until("the stream", |app| app.live);
    assert!(desk.app().unresolved.is_empty());
    let thread = desk.thread.clone();
    desk.show(&thread);
    assert!(desk.text().starts_with("more mine # Sample"));
    desk.until_text("This save wasn’t confirmed");
    desk.save();
    desk.wait(200);
    assert_eq!(desk.calls("file.write"), 0, "saved before the check");
    desk.until_text("The file on disk has different text");
    desk.until("a quiet moment", |app| !app.features.files.reads.reading());
    // A refresh in the background doesn't swallow the press.
    desk.rt().update(|app, _| {
        super::doc::read(app);
        assert!(app.features.files.reads.reading());
    });
    desk.press("button", "I checked both files");
    desk.until_text("Something else changed this file");
    desk.press("button", "Save");
    desk.until_shown("button", "Save my version");
    desk.until("the diff", |app| {
        doc(app).compare.as_ref().is_some_and(|c| c.ready)
    });
    desk.press("button", "Save my version");
    desk.until("the save", |app| !doc(app).dirty());
    assert!(desk.disk("README.md").starts_with("more mine # Sample"));
}

#[test]
fn a_save_cut_off_by_a_disconnect_is_unconfirmed() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    let api = desk.tokio.block_on(desk.server.owner()).unwrap();
    // The connection ends before the reply can be delivered.
    desk.rt().update(|app, _| {
        super::doc::save(app);
        assert!(doc(app).saving());
        app.connected(api);
    });
    desk.until("the stream", |app| app.live);
    let thread = desk.thread.clone();
    desk.show(&thread);
    desk.until_text("This save wasn’t confirmed");
    assert!(!doc(desk.app()).saving());
    // The server still carries it out, maybe after the first look at the disk.
    desk.until("the save to show up on disk", |app| {
        doc(app).looked && !doc(app).dirty() && !app.features.files.reads.reading()
    });
    desk.until_text("The file on disk matches your text");
    assert!(desk.text().starts_with("mine # Sample"));
    desk.press("button", "I checked both files");
    desk.type_text("later ");
    desk.save();
    desk.until("a new save", |app| !doc(app).dirty());
    assert!(desk.disk("README.md").starts_with("later mine # Sample"));
}

/// Every name and description in a tree, but not what an editor holds.
fn read_out(node: &Value) -> String {
    let own = ["name", "description", "placeholder"].map(|key| node[key].as_str());
    let mut words: String = own.into_iter().flatten().flat_map(|w| [w, "\n"]).collect();
    for child in node["children"].as_array().into_iter().flatten() {
        words += &read_out(child);
    }
    words
}

#[test]
fn names_and_text_from_the_repository_show_what_they_hide() {
    // Drawn as is, this one reads “photoexe.txt”.
    let raw = "photo\u{202E}txt.exe";
    let seen = "photo\\u{202E}txt.exe";
    let folder = "do\u{200B}cs";
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        fs::create_dir(root.join(folder)).unwrap();
        fs::write(root.join(folder).join(raw), "plain\nneedle\u{2066}\n").unwrap();
        fs::write(root.join("mixed.txt"), "one\r\ntwo\nthree\r\n").unwrap();
    });
    // Keys hold the real path, but nobody reads those.
    let shows = |desk: &mut Desk, words: &str| {
        let tree: Value = serde_json::from_str(&desk.tree()).unwrap();
        let read = read_out(&tree);
        assert!(!read.contains(['\u{202E}', '\u{200B}']), "{read}");
        assert!(read.contains(words), "{words}\n{read}");
    };
    desk.fill("Search in files", "needle");
    desk.until_shown("treeitem", &format!("{seen} · do\\u{{200B}}cs"));
    desk.until_shown("treeitem", "needle\\u{2066}");
    shows(&mut desk, "do\\u{200B}cs");
    desk.press("button", "Clear");
    // Mixed line endings are ordinary.
    desk.open("mixed.txt");
    assert!(!desk.shows_text("direction-changing"));
    desk.press("button", "Back to files");
    desk.press("treeitem", "do\\u{200B}cs");
    desk.open(seen);
    assert_eq!(doc(desk.app()).path, format!("{folder}/{raw}"));
    shows(
        &mut desk,
        "hidden or direction-changing characters, first on line 2",
    );
    desk.audit();
    desk.snap("files-hidden");

    desk.type_text("mine ");
    desk.press("button", "Back to files");
    shows(&mut desk, &format!("Your edits to {seen} aren’t saved"));
    desk.press("button", "Cancel");
    desk.press("button", "Discard edits");
    shows(&mut desk, &format!("{seen} goes back"));
    desk.press("button", "Cancel");
    desk.act(|app| assert!(!shell::may_quit(app)));
    shows(&mut desk, &format!("unsaved edits to {seen}"));
    desk.press("button", "Cancel");

    fs::write(desk.root.join(folder).join(raw), "theirs\u{202A}\n").unwrap();
    desk.until_text("Changed on disk");
    desk.press("button", "Compare");
    desk.until("the diff", |app| {
        doc(app).compare.as_ref().is_some_and(|c| c.ready)
    });
    shows(&mut desk, &format!("do\\u{{200B}}cs/{seen}"));
    desk.press("button", "Save my version");
    // The real path was sent, so the real file changed.
    desk.until("the save", |app| !doc(app).dirty());
    let saved = fs::read_to_string(desk.root.join(folder).join(raw)).unwrap();
    assert_eq!(saved, "mine plain\nneedle\u{2066}\n");

    // The note follows the text.
    desk.act(|app| doc_mut(app).edit.set_selection(0, usize::MAX));
    desk.fill(&format!("Contents of {seen}"), "clean");
    assert_eq!(desk.text(), "clean");
    assert!(!desk.shows_text("direction-changing"));
}

#[test]
fn a_wide_panel_shows_the_tree_beside_the_file() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        fs::create_dir_all(root.join("docs/a folder with quite a long name")).unwrap();
        fs::write(
            root.join("src/a very long file name that needs to be shortened somewhere.rs"),
            "//! Long.\n",
        )
        .unwrap();
        let code = (1..60)
            .map(|n| format!("/// Item {n}.\npub fn item_{n}(value: u32) -> u32 {{\n    value + {n} // add\n}}\n\n"))
            .collect::<String>();
        fs::write(root.join("src/lib.rs"), code).unwrap();
    });
    desk.act(|app| app.inspector.set_width(760.0));
    desk.press("treeitem", "src");
    desk.snap("files-wide-empty");
    desk.open("lib.rs");
    assert!(desk.shows("treeitem", "README.md"));
    desk.type_text("// edited\n");
    desk.audit();
    desk.snap("files-wide");
    desk.act(|app| app.inspector.set_width(320.0));
    desk.audit();
    desk.snap("files-narrow");
}

#[test]
fn a_search_can_stay_in_one_folder() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        for dir in ["docs", "src"] {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join("a.txt"), "needle here\n").unwrap();
        }
    });
    desk.until_shown("treeitem", "docs");
    desk.fill("Search in files", "needle");
    let count = |app: &App| app.features.files.search.found.as_ref().map(|f| f.count);
    desk.until("both", |app| count(app) == Some(2));
    desk.press("combobox", "Look in");
    desk.press("option", "docs");
    desk.until("one", |app| count(app) == Some(1));
    desk.audit();
    desk.snap("files-search-folder");
    desk.press("combobox", "Look in");
    desk.press("option", "Everywhere");
    desk.until("both again", |app| count(app) == Some(2));
}

#[test]
fn a_change_during_a_search_searches_again() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        fs::write(root.join("a.txt"), "needle\n").unwrap();
    });
    desk.until_shown("treeitem", "a.txt");
    let count = |app: &App| app.features.files.search.found.as_ref().map(|f| f.count);
    desk.fill("Search in files", "needle");
    desk.until("one", |app| count(app) == Some(1));
    let before = desk.calls("file.search");
    desk.rt().update(|app, _| {
        super::search::run(app);
        super::search::again(app);
        super::search::again(app);
    });
    desk.until("both searches", |app| !app.features.files.search.busy());
    assert_eq!(desk.calls("file.search"), before + 2);
    // Results from everywhere never stand under one folder's name.
    desk.rt()
        .update(|app, _| super::search::within(app, Some("src".into())));
    assert_eq!(count(desk.app()), None);
}

#[test]
fn files_open_close_and_reset_without_losing_the_place() {
    let mut desk = Desk::new();
    desk.until_shown("treeitem", "README.md");
    desk.rt().focus_by_role("tree", "Files");
    desk.settle();
    desk.key(Key::End);
    desk.key(Key::Enter);
    desk.until("the file", |app| app.features.files.doc.is_some());
    desk.until_focused("Back to files");
    desk.key(Key::Text(" ".into()));
    desk.until("the list", |app| app.features.files.doc.is_none());
    desk.settle();
    assert!(["Files", "README.md"].contains(&desk.focused().as_str()));
    desk.open("README.md");
    desk.type_text("mine ");
    desk.space("button", "Save");
    desk.until_focused("Contents of README.md");
    desk.until("the save", |app| !doc(app).saving());
    desk.type_text("more ");
    // Discarding would race the save, so it waits for the person to retry.
    desk.space("button", "Discard edits");
    desk.act(|app| {
        doc_mut(app).pretend_saving(true);
        let ask = app.confirm.take().expect("the question");
        (ask.run)(app);
        doc_mut(app).pretend_saving(false);
    });
    assert!(desk.tree().contains("still being saved"));
    desk.space("button", "Discard edits");
    desk.until("the question", |app| app.confirm.is_some());
    desk.space("button", "Discard edits");
    desk.until_focused("Contents of README.md");
}

#[test]
fn comparing_goes_to_the_way_back() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    desk.write("README.md", "theirs\n");
    desk.until_text("Changed on disk");
    desk.leads("Compare", "Keep editing");
}

/// Only a press on Compare moves the keyboard, not the next change on disk.
#[test]
fn a_newer_comparison_leaves_the_keyboard_alone() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    desk.write("README.md", "theirs\n");
    desk.until_text("Changed on disk");
    desk.press("button", "Compare");
    desk.until("the diff", |app| doc(app).compare.as_ref().unwrap().ready);
    desk.ui.act(|app| app.focus = Some("composer-text".into()));
    desk.paste("please also ");
    desk.write("README.md", "theirs, once more\n");
    desk.until("the newer diff", |app| {
        let doc = doc(app);
        let newer = matches!(&doc.disk, Some(super::doc::Disk::Changed { text, .. })
            if text.contains("once more"));
        newer && doc.compare.as_ref().unwrap().ready
    });
    assert_eq!(desk.focused(), "Message");
    desk.paste("fix the tests");
    let thread = desk.thread.clone();
    let words = crate::features::composer::words(desk.app(), &thread);
    assert_eq!(words, "please also fix the tests");
}

/// The panel gets less room than it was given in a large window.
#[test]
fn a_squeezed_panel_shows_one_column() {
    let mut desk = Desk::new();
    desk.resize(1400.0, 800.0);
    desk.act(|app| app.inspector.set_width(700.0));
    desk.open("README.md");
    assert!(!desk.shows("button", "Back to files"), "{}", desk.tree());
    desk.resize(900.0, 540.0);
    assert!(desk.shows("button", "Back to files"), "{}", desk.tree());
    desk.snap("files-squeezed");
}

/// Tab indents in the editor, so it says how to leave, and that works.
#[test]
fn the_editor_says_how_to_leave_it() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.rt().focus_by_role("textbox", "Contents of README.md");
    desk.settle();
    assert!(desk.described().contains("Escape, then Tab"));
    let before = desk.text();
    desk.key(Key::Escape);
    desk.key(Key::Tab);
    assert_ne!(desk.focused(), "Contents of README.md");
    assert_eq!(desk.text(), before);
}

#[test]
fn closing_a_notice_goes_back_to_the_open_file() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    let before = desk.focused();
    desk.act(|app| app.notices.clear());
    desk.act(|app| app.notify("Something finished"));
    desk.click("button", "Close notice");
    desk.settle();
    assert_eq!(desk.focused(), before);
}

#[test]
fn a_long_comparison_scrolls_by_keyboard() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    let many: String = (0..200).map(|n| format!("their line {n}\n")).collect();
    desk.write("README.md", &many);
    desk.until_text("Changed on disk");
    desk.press("button", "Compare");
    desk.until("the diff", |app| doc(app).compare.as_ref().unwrap().ready);
    assert!(desk.tab_reaches("Your text next to the file on disk"));
    desk.audit();
    desk.snap("files-compare-focus");
    desk.ui.key(Key::PageDown);
    assert!(desk.scrolled("files-diff/scroll-scroll-area/scroll") > 100.0);
    desk.ui.key(Key::Home);
    assert!(desk.scrolled("files-diff/scroll-scroll-area/scroll") < 1.0);
}

/// Changes says that a renewed token can't repeat what the old one sent. Files
/// has the same button and the same cost.
#[test]
fn continue_says_that_unconfirmed_saves_cant_be_retried() {
    let mut mac = Mac::new();
    mac.open_files();
    let project = mac.project.clone();
    // What a lost reply leaves behind.
    let input = lil_rune_core::protocol::WriteFile {
        request_id: fresh_id(),
        project_id: project.clone(),
        thread_id: None,
        path: "README.md".into(),
        version: "0".into(),
        text: "x".into(),
    };
    let api = mac.api.clone();
    let item = api
        .prepare(
            methods::FILE_WRITE,
            &input,
            Some(&project),
            "Save README.md",
        )
        .unwrap();
    mac.ui.act(move |app| {
        app.unresolved.push(crate::app::Unresolved {
            item,
            failure: None,
            retrying: false,
        });
    });
    for trusted in [false, true] {
        mac.owner(
            methods::PROJECT_BIND,
            json!({"projectId": project, "path": mac.root, "trusted": trusted}),
        );
    }
    mac.ui.until("File access ended", |app| {
        app.features.files.halted.is_some()
    });
    let files = mac.ui.tree();
    assert!(files.contains("File access ended"));
    mac.ui
        .until("the trusted project", |app| app.shared.projects[0].trusted);
    mac.ui.press("button", "Continue");
    mac.ui.until("the files again", |app| {
        app.features.files.halted.is_none() && app.features.files.browse.loaded()
    });
    mac.ui.until_says(
        "Access was renewed since, so it can’t be retried safely. Check what happened.",
    );
    let cost = "Unconfirmed actions in this project can’t be retried after that.";
    assert!(files.contains(cost), "nobody said so before Continue");
}

#[test]
fn showing_more_items_keeps_the_place() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        fs::create_dir_all(root.join("many")).unwrap();
        for n in 0..620 {
            fs::write(root.join(format!("many/f{n:03}.txt")), "").unwrap();
        }
    });
    desk.press("treeitem", "many");
    let rows = |app: &App| {
        app.features
            .files
            .browse
            .tree
            .children(Some("many"))
            .count()
    };
    desk.until("the first items", |app| rows(app) == 201);
    desk.rt().focus_by_role("tree", "Files");
    desk.settle();
    desk.key(Key::End);
    while desk.app().features.files.browse.tree.cursor() != Some("many//more") {
        desk.key(Key::Up);
    }
    let at = desk
        .app()
        .features
        .files
        .browse
        .tree
        .cursor()
        .map(str::to_owned);
    desk.key(Key::Enter);
    desk.until("the most items", |app| rows(app) == 501);
    desk.pause();
    let now = desk
        .app()
        .features
        .files
        .browse
        .tree
        .cursor()
        .map(str::to_owned);
    let focus = desk.focused();
    desk.key(Key::Down);
    let next = desk
        .app()
        .features
        .files
        .browse
        .tree
        .cursor()
        .map(str::to_owned);
    assert!(
        now.is_some(),
        "pressed {at:?}, then the cursor is {now:?}, focus {focus:?}; Down goes to {next:?}"
    );
}

#[test]
fn a_closed_result_stays_closed() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        for n in 0..4 {
            fs::write(root.join(format!("n{n}.txt")), "needle here\n").unwrap();
        }
    });
    desk.until_shown("treeitem", "n0.txt");
    desk.fill("Search in files", "needle");
    let count = |app: &App| app.features.files.search.found.as_ref().map(|f| f.count);
    desk.until("four", |app| count(app) == Some(4));
    let open = |app: &App| app.features.files.search.hits.is_expanded("n0.txt");
    desk.press("treeitem", "n0.txt");
    assert!(!open(desk.app()), "it closes");
    desk.write("other.txt", "nothing to see\n");
    let before = desk.calls("file.search");
    desk.rt().update(|app, _| super::search::again(app));
    desk.until("another search", |app| !app.features.files.search.busy());
    assert!(desk.calls("file.search") > before);
    desk.settle();
    assert!(!open(desk.app()), "a change elsewhere opened it again");
}

/// Words copied from a file with Windows line endings, pasted into another.
#[test]
fn pasted_windows_lines_keep_one_ending_each() {
    let mut desk = Desk::new();
    desk.write("README.md", "one\r\ntwo\r\n");
    desk.open("README.md");
    desk.type_text("");
    desk.paste("a\r\nb\r\n");
    desk.save();
    desk.until("the save", |app| !doc(app).dirty());
    assert_eq!(desk.disk("README.md"), "a\r\nb\r\none\r\ntwo\r\n");
}

/// The same into a file that uses plain ones.
#[test]
fn pasted_windows_lines_in_a_plain_file() {
    let mut desk = Desk::new();
    desk.write("README.md", "one\ntwo\n");
    desk.open("README.md");
    desk.type_text("");
    desk.paste("a\r\nb\r\n");
    desk.save();
    desk.until("the save", |app| !doc(app).dirty());
    assert_eq!(desk.disk("README.md"), "a\nb\none\ntwo\n");
}

#[test]
fn discarding_edits_to_a_deleted_file_keeps_focus() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    fs::remove_file(desk.root.join("README.md")).unwrap();
    desk.until_text("Deleted on disk");
    desk.space("button", "Discard edits");
    desk.until("the question", |app| app.confirm.is_some());
    desk.space("button", "Discard edits");
    desk.wait(1500);
    let at = desk.focused();
    desk.snap("gone");
    assert!(!at.is_empty());
}

#[test]
fn discarding_says_when_the_text_is_the_last_copy() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    fs::remove_file(desk.root.join("README.md")).unwrap();
    desk.until_text("Deleted on disk");
    desk.space("button", "Discard edits");
    let body = desk.app().confirm.as_ref().unwrap().body.clone();
    desk.snap("gone-ask");
    desk.space("button", "Discard edits");
    desk.wait(800);
    assert!(body.contains("the only copy"), "{body}");
}

fn deleted_under(desk: &mut Desk) {
    desk.open("README.md");
    desk.type_text("mine ");
    fs::remove_file(desk.root.join("README.md")).unwrap();
    desk.until_text("Deleted on disk");
}

/// Closing asks as if the edits could be saved, though this is the last copy.
#[test]
fn closing_a_deleted_file_says_it_is_the_last_copy() {
    let mut desk = Desk::new();
    deleted_under(&mut desk);
    desk.press("button", "Back to files");
    let body = desk.app().confirm.as_ref().unwrap().body.clone();
    // What the question tells the person to do does nothing.
    desk.press("button", "Cancel");
    desk.save();
    desk.wait(300);
    desk.press("button", "Back to files");
    desk.press("button", "Discard edits");
    desk.wait(500);
    assert!(body.contains("only copy"), "{body}");
    assert!(desk.app().features.files.doc.is_none());
}

/// The file goes while the question is open.
#[test]
fn a_file_deleted_during_the_question() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    desk.press("button", "Discard edits");
    fs::remove_file(desk.root.join("README.md")).unwrap();
    desk.until("the deletion", |app| {
        matches!(
            doc(app).disk,
            Some(crate::features::files::doc::Disk::Deleted)
        )
    });
    desk.wait(500);
    desk.press("button", "Discard edits");
    let again = desk.app().confirm.as_ref().map(|c| c.body.clone());
    assert!(again.is_some_and(|body| body.contains("only copy")));
    assert!(desk.shows("button", "Cancel"));
    desk.press("button", "Cancel");
    assert!(desk.app().features.files.doc.is_some());
    assert!(desk.shows_text("mine"));
}

/// Every step through the window: disconnect, then connect somewhere else.
#[test]
fn another_server_asks_before_dropping_edits() {
    let mut desk = Desk::new();
    desk.open("README.md");
    desk.type_text("mine ");
    desk.act(|app| app.go(Route::Settings(crate::app::Section::Connection)));
    desk.press("button", "Disconnect…");
    let promise = desk.app().confirm.as_ref().unwrap().body.clone();
    desk.press("button", "Disconnect");
    assert_eq!(super::unsaved(desk.app()), ["unsaved edits to README.md"]);
    // Quitting here would ask first.
    desk.act(|app| {
        assert!(!shell::may_quit(app));
        app.confirm = None;
    });
    let stranger = Server::start();
    if !desk.shows("textbox", "Address") {
        desk.press("button", "Connect to a server");
    }
    desk.fill("Address", &stranger.url);
    desk.rt().click("token");
    desk.settle();
    desk.rt().paste(&stranger.token);
    desk.settle();
    desk.snap("other-server");
    desk.press("button", "Connect");
    desk.until("the other server or a question", |app| {
        app.live || app.confirm.is_some()
    });
    let body = &desk.app().confirm.as_ref().expect("a question").body;
    assert!(body.contains("unsaved edits to README.md"), "{body}");
    assert!(promise.contains("this server again"), "{promise}");
    desk.snap("other-server-asks");
    // Saying no loses nothing and leads back to the button.
    desk.press("button", "Cancel");
    desk.settle();
    assert_eq!(super::unsaved(desk.app()), ["unsaved edits to README.md"]);
    assert!(desk.app().api.is_none());
    assert_eq!(desk.focused(), "Connect");
    desk.press("button", "Connect");
    desk.until("the question again", |app| app.confirm.is_some());
    desk.press("button", "Connect anyway");
    desk.until("the other server", |app| app.live);
    assert!(super::unsaved(desk.app()).is_empty());
}

/// The project gains its first folder while the keyboard is on a result.
#[test]
fn a_first_folder_keeps_the_place_in_the_results() {
    let mut desk = Desk::with(Ui::start(), "sample", |root| {
        let _ = fs::remove_dir_all(root.join("src"));
        for n in 0..3 {
            fs::write(root.join(format!("n{n}.txt")), "needle\n").unwrap();
        }
    });
    desk.until_shown("treeitem", "n0.txt");
    let known = desk.app().features.files.browse.known().len();
    assert_eq!(known, 0, "there is a folder already");
    desk.fill("Search in files", "needle");
    desk.until("results", |app| app.features.files.search.found.is_some());
    desk.rt().focus_by_role("tree", "Search results");
    desk.settle();
    let before = desk.focused();
    assert!(!before.is_empty());
    fs::create_dir(desk.root.join("first")).unwrap();
    desk.wait(3000);
    if desk.app().features.files.browse.known().is_empty() {
        desk.act(|app| super::refresh(app, &crate::Hint::Everything));
        desk.until("the folder", |app| {
            !app.features.files.browse.known().is_empty()
        });
    }
    assert!(!desk.app().features.files.browse.known().is_empty());
    desk.pause();
    assert_eq!(desk.focused(), before);
}

/// Pressing Continue after access ended.
#[test]
fn continuing_with_files_keeps_the_keyboard() {
    let mut desk = Desk::new();
    desk.act(|app| {
        let failure = Failure::Rejected {
            status: 401,
            code: "unauthorized".into(),
            message: "This token isn’t valid".into(),
        };
        assert!(super::halt(app, &failure));
    });
    desk.space("button", "Continue");
    desk.wait(500);
    desk.until_any_focus();
}
