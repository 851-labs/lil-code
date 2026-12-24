//! Pairing runs between two real servers over loopback, each with its own
//! window. Imports read synthetic files in a temporary home folder.

use super::import::PAGE;
use crate::{App, Route, Section, app::now_ms, testing::Ui};
use lil_rune_core::{
    connect_direct,
    protocol::Projects,
    testing::{LossyProxy, Server},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

fn visit(ui: &mut Ui, section: Section) {
    ui.act(|app| app.go(Route::Settings(section)));
}

/// Scroll a control into view, then press it.
#[track_caller]
fn press(ui: &mut Ui, role: &str, name: &str) {
    ui.until_shown(role, name);
    let scroll = rune::a11y::Action::ScrollIntoView;
    ui.rt()
        .accessibility_action_by_role(role, name, scroll, None)
        .ok();
    glide(ui);
    ui.press(role, name);
}

fn glide(ui: &mut Ui) {
    for _ in 0..60 {
        ui.rt().frame(1.0 / 60.0);
    }
}

/// Paste into the masked field. Rune hides masked fields from role queries,
/// so find it by key.
#[track_caller]
fn paste(ui: &mut Ui, words: &str) {
    let scroll = rune::a11y::Action::ScrollIntoView;
    ui.rt().accessibility_action("join-code", scroll, None);
    glide(ui);
    ui.rt().click("join-code");
    ui.settle();
    ui.rt().paste(words);
    ui.settle();
}

/// Check and draw this screen without the window's passing notices.
#[track_caller]
fn look(ui: &mut Ui, name: &str) {
    ui.act(|app| app.notices.clear());
    ui.audit();
    ui.snap(name);
}

fn devices(ui: &mut Ui) {
    visit(ui, Section::Devices);
    ui.until("the device list", |app| {
        app.features.devices.pairing.group.is_some()
    });
}

fn device() -> Ui {
    Ui::with(Server::with(&["--peer-bind", "127.0.0.1:0"]), |server| {
        Box::pin(server.owner())
    })
}

/// Create an invitation with the button and return what Copy puts on the
/// clipboard.
fn invite(ui: &mut Ui) -> Zeroizing<String> {
    let board = rune::clipboard::memory();
    ui.rt().use_clipboard(&board);
    press(ui, "button", "Create invitation");
    ui.until("an invitation", |app| {
        app.features.devices.pairing.invitation.is_some()
    });
    press(ui, "button", "Copy code");
    ui.settle();
    Zeroizing::new(board.text().expect("the copied invitation").to_string())
}

fn join(ui: &mut Ui, code: &str) {
    paste(ui, code);
    press(ui, "button", "Join…");
    press(ui, "button", "Join group");
}

fn peers(app: &App) -> usize {
    let group = app.features.devices.pairing.group.as_ref();
    group.map_or(0, |g| g.devices.len())
}

fn id(ui: &mut Ui) -> String {
    ui.app().api.as_ref().unwrap().device_id().to_owned()
}

fn attempts(ui: &mut Ui, method: &str) -> usize {
    let log = ui.app().api.as_ref().unwrap().log();
    log.iter().filter(|call| call.method == method).count()
}

/// Two windows whose servers were paired by pressing the app's controls.
fn paired() -> (Ui, Ui) {
    let (mut a, mut b) = (device(), device());
    devices(&mut a);
    devices(&mut b);
    let code = invite(&mut a);
    join(&mut b, &code);
    b.until("both devices", |app| peers(app) == 2);
    a.until("the new device", |app| peers(app) == 2);
    (a, b)
}

/// No file under `dir` holds this text.
fn absent(dir: &Path, secret: &str) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            absent(&entry.path(), secret);
        } else if let Ok(bytes) = fs::read(entry.path()) {
            let found = bytes.windows(secret.len()).any(|w| w == secret.as_bytes());
            assert!(!found, "a secret was saved to {:?}", entry.path());
        }
    }
}

#[test]
fn two_servers_pair_sync_and_part() {
    let (mut a, mut b) = (device(), device());
    devices(&mut a);
    devices(&mut b);
    look(&mut a, "devices-alone");
    assert!(a.tree().contains("Other computers can’t connect yet"));

    let code = invite(&mut a);
    assert!(code.starts_with("lil-code:1:"));
    assert!(!a.tree().contains(code.as_str()), "the code is masked");
    look(&mut a, "devices-invitation");
    press(&mut a, "button", "Show code");
    a.snap("devices-invitation-shown");
    press(&mut a, "button", "Hide code");

    paste(&mut b, &code);
    assert!(!b.tree().contains(code.as_str()), "the field is masked");
    press(&mut b, "button", "Join…");
    assert!(b.tree().contains("API keys"));
    b.snap("devices-join-confirm");
    press(&mut b, "button", "Join group");
    assert!(b.app().features.devices.pairing.code.0.text.is_empty());
    b.until("both devices", |app| peers(app) == 2);
    a.until("the new device", |app| {
        peers(app) == 2 && app.features.devices.pairing.invitation.is_none()
    });
    assert!(a.sent("device.invite") && a.sent("device.list") && b.sent("device.join"));
    absent(&a.server.dir.path().join("outbox"), &code);
    absent(&b.server.dir.path().join("outbox"), &code);

    let (first, second) = (id(&mut a), id(&mut b));
    let seen = b.call("device.list", json!({}));
    assert_eq!(seen["founderId"], first.as_str());

    // Contact arrives with no hint, so a reload finds it.
    let start = Instant::now();
    while !a.tree().contains("In contact") {
        assert!(start.elapsed() < Duration::from_secs(15), "{}", a.tree());
        std::thread::sleep(Duration::from_millis(250));
        a.act(super::pairing::load);
    }
    look(&mut a, "devices-paired");
    look(&mut b, "devices-member");
    // Only the founder changes who's in the group.
    assert!(b.tree().contains("Only the founder"));
    assert!(!b.shows("button", "Create invitation") && !b.shows("button", "Join…"));
    let remove = format!("Remove Device {}", &second[..8]);
    assert!(!b.shows("button", &format!("Remove Device {}", &first[..8])));

    press(&mut a, "button", &remove);
    assert!(a.tree().contains("It keeps every conversation"));
    a.snap("devices-remove");
    press(&mut a, "button", "Cancel");
    assert_eq!(attempts(&mut a, "device.revoke"), 0);
    press(&mut a, "button", &remove);
    press(&mut a, "button", "Remove device");
    a.until("one device", |app| peers(app) == 1);
    assert!(a.sent("device.revoke"));
    let after = a.call("device.list", json!({}));
    assert_eq!(after["revoked"], json!([second]));
    assert!(a.tree().contains("These devices can’t rejoin"));
    look(&mut a, "devices-removed");
}

#[test]
fn dismissing_or_expiry_forgets_an_invitation() {
    let mut ui = device();
    devices(&mut ui);
    let first = invite(&mut ui);
    press(&mut ui, "button", "Replace");
    ui.until("a different code", |app| {
        let shown = app.features.devices.pairing.invitation.as_ref();
        shown.is_some_and(|shown| *shown.code != *first)
    });
    press(&mut ui, "button", "Dismiss");
    assert!(ui.app().features.devices.pairing.invitation.is_none());
    assert!(ui.shows("button", "Create invitation"));

    invite(&mut ui);
    ui.act(|app| {
        let shown = app.features.devices.pairing.invitation.as_mut();
        shown.unwrap().expires_at = now_ms();
    });
    ui.until("the code to expire", |app| {
        app.features.devices.pairing.invitation.is_none()
    });
    assert!(ui.tree().contains("The invitation expired"));
}

#[test]
fn a_wrong_or_used_invitation_is_explained_and_cleared() {
    let (mut a, _b) = paired();
    let code = invite(&mut a);
    let mut c = device();
    devices(&mut c);
    // Keep the shape and the founder's address, so the founder refuses it.
    let mut wrong = code.to_string();
    let last = wrong.pop().unwrap();
    wrong.push(if last == 'A' { 'Q' } else { 'A' });
    join(&mut c, &wrong);
    c.until("the refusal", |app| {
        app.features.devices.pairing.join_failure.is_some()
    });
    assert!(c.tree().contains("Couldn’t join"));
    assert!(c.app().features.devices.pairing.code.0.text.is_empty());
    assert!(c.app().unresolved.is_empty());
    look(&mut c, "devices-join-failed");
    // The real one still works, once.
    join(&mut c, &code);
    c.until("three devices", |app| peers(app) == 3);
}

#[test]
fn a_join_with_a_lost_reply_is_retried_exactly_and_never_saved() {
    let mut a = device();
    devices(&mut a);
    let code = invite(&mut a);
    let server = Server::with(&["--peer-bind", "127.0.0.1:0"]);
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let mut b = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    devices(&mut b);
    proxy.lose_replies(true);
    join(&mut b, &code);
    b.until("the lost reply", |app| app.unresolved.len() == 1);
    assert!(b.app().features.devices.pairing.code.0.text.is_empty());
    absent(&b.server.dir.path().join("outbox"), &code);
    assert!(!b.tree().contains(code.as_str()));
    proxy.lose_replies(false);
    press(&mut b, "button", "Retry same request");
    b.until("the original join", |app| {
        app.unresolved.is_empty() && peers(app) == 2
    });
}

#[test]
fn a_server_started_offline_says_so() {
    let mut server = Server::start();
    server.reopen(&["--offline"]);
    let ui = &mut Ui::with(server, |server| Box::pin(server.owner()));
    devices(ui);
    assert!(
        ui.tree()
            .contains("This server isn’t listening for devices")
    );
    look(ui, "devices-offline");
    // The button is off, so pressing it sends nothing.
    ui.refuse("button", "Create invitation");
    assert_eq!(attempts(ui, "device.invite"), 0);
    press(ui, "button", "Connection settings");
    assert!(ui.app().route == Route::Settings(Section::Connection));
}

#[test]
fn a_narrow_token_sees_neither_devices_nor_import() {
    let mut ui = Ui::with(Server::start(), |server| {
        Box::pin(server.scoped(&["read", "run", "approve"], None))
    });
    visit(&mut ui, Section::Devices);
    assert!(ui.tree().contains("Only the owner can see devices"));
    ui.audit();
    visit(&mut ui, Section::Import);
    assert!(ui.tree().contains("Only the owner can import sessions"));
    ui.audit();
    for method in super::METHODS {
        assert_eq!(attempts(&mut ui, method), 0, "{method}");
    }
}

// Import

const SESSION: &str = "00000000-1111-4222-8333-444444444444";

fn event(kind: &str, text: &str) -> Value {
    json!({"type":"event_msg","payload":{"type":kind,"message":text}})
}

struct Demo {
    ui: Ui,
    folder: PathBuf,
    home: PathBuf,
}

impl Demo {
    fn new() -> Self {
        let mut ui = Ui::with(Server::start(), |server| Box::pin(server.owner()));
        let id = ui.project("sample");
        let home = ui.server.dir.path().join("home");
        for folder in [".codex/sessions", ".claude/projects/sample"] {
            fs::create_dir_all(home.join(folder)).unwrap();
        }
        let folder = ui.server.dir.path().canonicalize().unwrap().join("sample");
        let list: Projects = serde_json::from_value(ui.call("project.list", json!({}))).unwrap();
        assert_eq!(list.projects[0].project_id, id);
        // `sidebar` owns this list.
        ui.act(|app| app.shared.projects = list.projects);
        visit(&mut ui, Section::Import);
        Self { ui, folder, home }
    }

    fn write(&self, path: &str, rows: &[Value]) {
        let path = self.home.join(path);
        let lines: Vec<_> = rows.iter().map(ToString::to_string).collect();
        fs::write(&path, lines.join("\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn codex(&self, extra: &[Value]) {
        let mut rows = vec![
            json!({"type":"session_meta","payload":{"id":SESSION,"cwd":self.folder}}),
            event("user_message", "Write a small test for the parser"),
            json!({"type":"event_msg","payload":{"type":"agent_reasoning","text":"secret thoughts"}}),
            event("agent_message", "Done. I added one test and it passes."),
            event("user_message", "Show me the result"),
            event("agent_message", "Authorization: Bearer example"),
        ];
        rows.extend_from_slice(extra);
        self.write(".codex/sessions/one.jsonl", &rows);
    }

    fn preview(&mut self, path: &str) {
        self.ui.fill("Session file", path);
        press(&mut self.ui, "button", "Preview");
        self.reviewed();
    }

    fn reviewed(&mut self) {
        self.ui.until("the preview", |app| {
            app.features.devices.import.review.is_some()
        });
    }

    fn approve(&mut self) {
        press(
            &mut self.ui,
            "checkbox",
            "I’ve read this text and it’s fine to share",
        );
        press(&mut self.ui, "button", "Import history");
    }

    fn threads(&self) -> Vec<Value> {
        let list = self
            .ui
            .call("thread.list", json!({"includeArchived": true}));
        list["threads"].as_array().unwrap().clone()
    }
}

#[test]
fn a_reviewed_codex_session_is_copied_once() {
    let mut demo = Demo::new();
    demo.codex(&[]);
    look(&mut demo.ui, "import-empty");
    demo.preview("one.jsonl");
    let tree = demo.ui.tree();
    for words in [
        "4 messages  ·  2 prompts  ·  2 replies  ·  1 hidden",
        "It doesn’t resume the original session",
        "Left out: tool activity",
        "[Sensitive message omitted]",
        "Every paired device gets a copy",
    ] {
        assert!(tree.contains(words), "missing {words}");
    }
    assert!(!tree.contains("secret thoughts") && !tree.contains("Bearer"));
    look(&mut demo.ui, "import-preview");
    // Nothing is shared until it's been reviewed.
    demo.ui.refuse("button", "Import history");
    assert_eq!(attempts(&mut demo.ui, "session.import"), 0);
    assert!(demo.threads().is_empty());
    demo.approve();
    demo.ui
        .until("the conversation", |app| app.thread_id().is_some());
    assert!(demo.ui.sent("session.preview") && demo.ui.sent("session.import"));
    let opened = demo.ui.app().thread_id().unwrap().to_owned();
    let threads = demo.threads();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0]["threadId"], opened.as_str());
    assert_eq!(threads[0]["imported"]["historyOnly"], true);

    // The same text again opens the same conversation.
    visit(&mut demo.ui, Section::Import);
    demo.ui.act(|app| {
        let thread = lil_rune_core::model::read(&threads[0]).unwrap();
        app.shared.threads = vec![thread];
    });
    demo.preview("one.jsonl");
    assert!(demo.ui.tree().contains("Already imported"));
    demo.approve();
    demo.ui
        .until("the conversation", |app| app.thread_id().is_some());
    assert_eq!(demo.ui.app().thread_id(), Some(opened.as_str()));
    assert_eq!(demo.threads().len(), 1);

    // A longer version is refused and says why.
    visit(&mut demo.ui, Section::Import);
    demo.codex(&[event("agent_message", "One more thing.")]);
    demo.preview("one.jsonl");
    assert!(
        demo.ui
            .tree()
            .contains("An earlier version is already imported")
    );
    demo.approve();
    demo.ui.until("the refusal", |app| {
        let failure = &app.features.devices.import.failure;
        failure.as_ref().is_some_and(|f| f.is("session_changed"))
    });
    assert!(demo.ui.tree().contains("won’t overwrite"));
    demo.ui
        .until_shown("alert", "An earlier version is already imported. The server won’t overwrite that conversation with newer text. Nothing changed. You can open the earlier copy above.");
    look(&mut demo.ui, "import-refused");
    assert_eq!(demo.threads().len(), 1);
    press(&mut demo.ui, "button", "Open it");
    assert_eq!(demo.ui.app().thread_id(), Some(opened.as_str()));
}

#[test]
fn a_session_that_changed_after_review_is_reviewed_again() {
    let mut demo = Demo::new();
    demo.codex(&[]);
    demo.preview("one.jsonl");
    demo.codex(&[event("agent_message", "Nobody has read this yet.")]);
    demo.approve();
    demo.ui.until("a second preview", |app| {
        let import = &app.features.devices.import;
        import.changed && import.review.is_some()
    });
    assert!(demo.threads().is_empty());
    assert!(!demo.ui.app().features.devices.import.confirmed);
    assert!(demo.ui.tree().contains("Nobody has read this yet."));
    assert!(demo.ui.tree().contains("changed since you reviewed it"));
    look(&mut demo.ui, "import-changed");
    demo.approve();
    demo.ui
        .until("the conversation", |app| app.thread_id().is_some());
    assert_eq!(demo.threads().len(), 1);
}

#[test]
fn a_claude_session_comes_from_the_file_picker() {
    let mut demo = Demo::new();
    let id = |n: u8| format!("00000000-1111-4222-8333-4444444444{n:02}");
    let row = |n: u8, parent: Option<u8>, role: &str, text: &str| {
        json!({"type":role,"uuid":id(n),"parentUuid":parent.map(id),"cwd":demo.folder,
            "sessionId":SESSION,"message":{"role":role,"content":text}})
    };
    let rows = [
        row(1, None, "user", "Status?"),
        row(2, Some(1), "assistant", "Ready"),
    ];
    let path = ".claude/projects/sample/session.jsonl";
    demo.write(path, &rows);
    press(&mut demo.ui, "radio", "Claude Code");
    press(&mut demo.ui, "button", "Choose file…");
    let full = demo.home.join(path);
    let (_, options) = demo.ui.rt().file_dialog().expect("a file dialog");
    assert!(
        options
            .directory
            .as_ref()
            .unwrap()
            .ends_with(".claude/projects")
    );
    demo.ui.rt().resolve_file_dialog(Some(full)).unwrap();
    demo.ui.settle();
    press(&mut demo.ui, "button", "Preview");
    demo.reviewed();
    demo.approve();
    demo.ui
        .until("the conversation", |app| app.thread_id().is_some());
    assert_eq!(demo.threads()[0]["imported"]["source"], "claude");
}

#[test]
fn a_file_the_server_wont_read_is_explained() {
    let mut demo = Demo::new();
    demo.ui.fill("Session file", "../../outside.jsonl");
    press(&mut demo.ui, "button", "Preview");
    demo.ui.until("the refusal", |app| {
        app.features.devices.import.failure.is_some()
    });
    assert!(demo.ui.tree().contains("Choose an owned .jsonl file"));
    // A session from another folder names the actual problem.
    let elsewhere = json!({"type":"session_meta","payload":{"id":SESSION,"cwd":"/elsewhere"}});
    demo.write(
        ".codex/sessions/two.jsonl",
        &[elsewhere, event("user_message", "Hi")],
    );
    demo.ui.act(|app| app.features.devices.import.path.clear());
    demo.ui.fill("Session file", "two.jsonl");
    assert!(demo.ui.app().features.devices.import.failure.is_none());
    press(&mut demo.ui, "button", "Preview");
    demo.ui
        .until_shown("alert", "This session isn’t from that project. Choose the project whose folder the session ran in. If you moved the folder, it can’t be matched.");
    look(&mut demo.ui, "import-mismatch");
}

#[test]
fn a_long_session_is_read_page_by_page() {
    let mut demo = Demo::new();
    let mut rows = vec![event("user_message", &"long words ".repeat(400))];
    for n in 1..=PAGE {
        rows.push(event("agent_message", &format!("Answer {n}.")));
    }
    demo.codex(&rows);
    demo.preview("one.jsonl");
    let last = format!("Answer {PAGE}.");
    assert!(!demo.ui.tree().contains(&last));
    press(&mut demo.ui, "button", "Show all of this message");
    assert!(!demo.ui.shows("button", "Show all of this message"));
    press(&mut demo.ui, "button", "Next");
    assert!(demo.ui.tree().contains(&last));
    press(&mut demo.ui, "button", "Previous");
    assert!(demo.ui.tree().contains("Write a small test"));
}

#[test]
fn import_needs_a_trusted_project() {
    let mut ui = Ui::start();
    visit(&mut ui, Section::Import);
    ui.until_says("Add a trusted project first");
    look(&mut ui, "import-no-project");
    press(&mut ui, "button", "Open projects");
    assert!(ui.app().route == Route::Settings(Section::Projects));
}

#[test]
fn both_views_fit_the_smallest_window() {
    let (mut a, _b) = paired();
    a.resize(760.0, 480.0);
    invite(&mut a);
    look(&mut a, "devices-small");
    let mut demo = Demo::new();
    demo.ui.resize(760.0, 480.0);
    demo.ui.act(|app| app.notices.clear());
    demo.codex(&[]);
    demo.ui
        .until("the project", |app| !app.shared.projects.is_empty());
    demo.ui.hold();
    demo.ui.act(|app| {
        app.shared.projects[0].name = "A very long project name that goes on and on".repeat(3);
    });
    demo.preview("one.jsonl");
    look(&mut demo.ui, "import-small");
    // Leaving the server drops what was read from it.
    demo.ui.act(App::disconnect);
    assert!(demo.ui.app().features.devices.import.review.is_none());
}

#[test]
fn an_invitation_is_made_and_replaced_by_keyboard() {
    let mut ui = device();
    devices(&mut ui);
    ui.space("button", "Create invitation");
    ui.until_focused("Copy code");
    ui.space("button", "Replace");
    ui.until_focused("Copy code");
    ui.until_shown("button", "Replace");
    ui.space("button", "Dismiss");
    ui.until_focused("Create invitation");
}

#[test]
fn pairing_keeps_focus_near_what_changed() {
    let (mut a, mut b) = (device(), device());
    devices(&mut a);
    devices(&mut b);
    invite(&mut a);
    a.space("button", "Copy code");
    a.act(|app| {
        let shown = app.features.devices.pairing.invitation.as_mut();
        shown.unwrap().expires_at = now_ms();
    });
    a.until_focused("Create invitation");
    let code = invite(&mut a);
    a.space("button", "Copy code");
    paste(&mut b, &code);
    b.space("button", "Join…");
    b.space("button", "Join group");
    b.until("both devices", |app| peers(app) == 2);
    b.until_focused("Devices");
    a.until("the new device", |app| peers(app) == 2);
    a.until_focused("Create invitation");
}

#[test]
fn tab_goes_on_after_an_import() {
    let mut demo = Demo::new();
    demo.codex(&[]);
    demo.preview("one.jsonl");
    demo.ui
        .space("checkbox", "I’ve read this text and it’s fine to share");
    demo.ui.space("button", "Import history");
    demo.ui
        .until("the conversation", |app| app.thread().is_some());
    demo.ui.hold();
    demo.ui.settle();
    demo.ui.key(rune::Key::Tab);
    let start = std::time::Instant::now();
    while demo.ui.focused().is_empty() {
        assert!(start.elapsed().as_secs() < 10, "Tab did nothing");
        std::thread::sleep(Duration::from_millis(10));
        demo.ui.settle();
    }
}

/// The server keeps one invitation, so a newer one ends the older.
#[test]
fn an_older_invitation_is_never_made_again() {
    use crate::recovery::{Act, tapped};
    for act in [Act::LoseRequest, Act::LoseReply] {
        let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
        devices(&mut a);
        tap.set("device.invite", act);
        press(&mut a, "button", "Create invitation");
        a.until("the loss", |app| app.unresolved.len() == 1);
        tap.pass();
        let code = invite(&mut a);
        assert!(a.app().unresolved.is_empty(), "{}", a.tree());
        let mut b = device();
        devices(&mut b);
        join(&mut b, &code);
        a.until("the new device", |app| peers(app) == 2);
    }
}

/// An invitation goes on working, so it stays in sight.
#[test]
fn reconnecting_keeps_an_invitation_and_a_typed_code() {
    let mut a = device();
    devices(&mut a);
    let code = invite(&mut a);
    a.reconnect();
    a.until_shown("button", "Copy code");
    let mut b = device();
    devices(&mut b);
    paste(&mut b, &code);
    b.reconnect();
    press(&mut b, "button", "Join…");
    press(&mut b, "button", "Join group");
    a.until("the new device", |app| {
        peers(app) == 2 && app.features.devices.pairing.invitation.is_none()
    });
    // Access that ended takes it away.
    invite(&mut a);
    a.act(|app| {
        app.disconnect();
        app.features.hide();
    });
    assert!(a.app().features.devices.pairing.invitation.is_none());
}

fn code(app: &App) -> Option<&str> {
    let shown = app.features.devices.pairing.invitation.as_ref();
    shown.map(|shown| shown.code.as_str())
}

/// The server had replaced it, and the app kept offering the dead one.
#[test]
fn a_replaced_invitation_is_shown_when_confirmed_later() {
    use crate::recovery::{Act, tapped};
    for again in [false, true] {
        let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
        devices(&mut a);
        let old = invite(&mut a);
        if again {
            tap.set("device.invite", Act::LoseReply);
            press(&mut a, "button", "Replace");
            a.until("the loss", |app| app.unresolved.len() == 1);
            tap.pass();
            press(&mut a, "button", "Retry same request");
        } else {
            tap.set("device.invite", Act::HoldReply);
            press(&mut a, "button", "Replace");
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(500) {
                a.settle();
            }
            a.reconnect();
            tap.pass();
        }
        let before = old.to_string();
        a.until("the new code", move |app| {
            code(app).is_some_and(|code| code != before)
        });
        let new = code(a.app()).unwrap().to_owned();
        let mut b = device();
        devices(&mut b);
        join(&mut b, &new);
        b.until("the group", |app| peers(app) == 2);
    }
}

#[test]
fn a_removal_confirmed_later_hides_the_invitation_it_ended() {
    use crate::recovery::{Act, tapped};
    let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
    devices(&mut a);
    let first = invite(&mut a);
    let mut b = device();
    devices(&mut b);
    join(&mut b, &first);
    a.until("the new device", |app| peers(app) == 2);
    invite(&mut a);
    let peer = id(&mut b);
    tap.set("device.revoke", Act::LoseReply);
    press(&mut a, "button", &format!("Remove Device {}", &peer[..8]));
    press(&mut a, "button", "Remove device");
    a.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    press(&mut a, "button", "Retry same request");
    a.until("the answer", |app| app.unresolved.is_empty());
    assert_eq!(code(a.app()), None);
}

/// The removal would end it, or already did. Only its answer says which.
#[test]
fn no_invitation_is_made_while_a_removal_is_open() {
    use crate::recovery::{Act, tapped};
    let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
    devices(&mut a);
    let first = invite(&mut a);
    let mut b = device();
    devices(&mut b);
    join(&mut b, &first);
    a.until("the new device", |app| peers(app) == 2);
    let peer = id(&mut b);
    tap.set("device.revoke", Act::HoldReply);
    press(&mut a, "button", &format!("Remove Device {}", &peer[..8]));
    press(&mut a, "button", "Remove device");
    a.until("the removal, by sync", |app| peers(app) == 1);
    assert!(ui_off(&mut a));
    tap.pass();
    a.until("the answer", |app| {
        app.features.devices.pairing.removing.is_none()
    });
    let code = invite(&mut a);
    // The same when the answer is lost.
    let mut c = device();
    devices(&mut c);
    join(&mut c, &code);
    a.until("the third device", |app| peers(app) == 2);
    // A notice can lie over the button for a moment.
    a.act(|app| app.notices.clear());
    let peer = id(&mut c);
    tap.set("device.revoke", Act::LoseReply);
    press(&mut a, "button", &format!("Remove Device {}", &peer[..8]));
    press(&mut a, "button", "Remove device");
    a.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    assert!(ui_off(&mut a));
    assert!(a.tree().contains("First settle the unconfirmed removal"));
    press(&mut a, "button", "Retry same request");
    a.until("the answer", |app| app.unresolved.is_empty());
    invite(&mut a);
}

/// Whether pressing "Create invitation" does nothing.
fn ui_off(ui: &mut Ui) -> bool {
    ui.act(super::pairing::invite);
    !ui.app().features.devices.pairing.inviting
}

#[test]
fn an_invitation_that_a_removal_ended_is_never_shown() {
    use crate::recovery::{Act, tapped};
    let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
    devices(&mut a);
    let first = invite(&mut a);
    let mut b = device();
    devices(&mut b);
    join(&mut b, &first);
    a.until("the new device", |app| peers(app) == 2);
    let peer = id(&mut b);
    tap.set("device.invite", Act::LoseReply);
    press(&mut a, "button", "Create invitation");
    a.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    press(&mut a, "button", &format!("Remove Device {}", &peer[..8]));
    press(&mut a, "button", "Remove device");
    a.until("the removal", |app| peers(app) == 1);
    a.until("the answer", |app| {
        app.features.devices.pairing.removing.is_none()
    });
    // Nothing is left to retry.
    a.until("the older one to go", |app| app.unresolved.is_empty());
    assert_eq!(code(a.app()), None);
}

#[test]
fn a_checked_removal_hides_the_invitation_it_ended() {
    use crate::recovery::{Act, tapped};
    let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
    devices(&mut a);
    let first = invite(&mut a);
    let mut b = device();
    devices(&mut b);
    join(&mut b, &first);
    a.until("the new device", |app| peers(app) == 2);
    invite(&mut a);
    let peer = id(&mut b);
    tap.set("device.revoke", Act::LoseReply);
    press(&mut a, "button", &format!("Remove Device {}", &peer[..8]));
    press(&mut a, "button", "Remove device");
    a.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    a.until("the removal by sync", |app| peers(app) == 1);
    press(&mut a, "button", "I checked it");
    a.until("settled", |app| app.unresolved.is_empty());
    assert_eq!(code(a.app()), None);
    assert!(a.app().features.devices.pairing.remove_failure.is_none());
}

#[test]
fn a_removal_from_elsewhere_puts_the_invitation_in_doubt() {
    let mut a = device();
    devices(&mut a);
    let first = invite(&mut a);
    let mut b = device();
    devices(&mut b);
    join(&mut b, &first);
    a.until("the new device", |app| peers(app) == 2);
    invite(&mut a);
    assert!(!a.tree().contains("was removed. If"));
    let peer = id(&mut b);
    a.call(
        "device.revoke",
        json!({"requestId": "other-window", "deviceId": peer}),
    );
    a.until("the removal by sync", |app| peers(app) == 1);
    assert!(a.tree().contains("A device was removed. If"));
    // A new one isn't in doubt.
    press(&mut a, "button", "Replace");
    a.until("the new code", |app| !app.features.devices.pairing.inviting);
    a.settle();
    assert!(!a.tree().contains("was removed. If"));
}

#[test]
fn a_long_preview_is_said_and_read_by_keyboard() {
    let mut demo = Demo::new();
    let long = "long words ".repeat(900);
    let mut extra = vec![event("agent_message", &long)];
    extra.extend((0..60).map(|n| event("user_message", &format!("line {n}"))));
    extra.push(event("agent_message", &long));
    demo.codex(&extra);
    let ui = &mut demo.ui;
    ui.resize(900.0, 540.0);
    ui.fill("Session file", "nope.jsonl");
    ui.space("button", "Preview");
    ui.until("the refusal", |app| {
        app.features.devices.import.failure.is_some()
    });
    ui.audit();
    ui.act(|app| app.features.devices.import.path.clear());
    ui.fill("Session file", "one.jsonl");
    ui.said();
    ui.space("button", "Preview");
    ui.hears("Preview ready: 66 messages");
    ui.space("button", "Show all of this message");
    ui.until_focused("Show less of this message");
    ui.space("button", "Show less of this message");
    ui.until_focused("Show all of this message");
    ui.until_in_sight();
    ui.space("button", "Next");
    ui.hears("Messages 26 to 50 of 66");
    ui.until_in_sight();
    ui.space("button", "Next");
    ui.hears("Messages 51 to 66 of 66");
    ui.until_in_sight();
}

#[test]
fn a_refused_import_keeps_its_button_in_sight() {
    let mut demo = Demo::new();
    demo.codex(&[]);
    demo.preview("one.jsonl");
    demo.approve();
    demo.ui.until("the copy", |app| app.thread_id().is_some());
    demo.codex(&[event("agent_message", "One more thing.")]);
    visit(&mut demo.ui, Section::Import);
    demo.ui.resize(760.0, 480.0);
    demo.ui.act(|app| app.notices.clear());
    demo.preview("one.jsonl");
    let consent = "I’ve read this text and it’s fine to share";
    press(&mut demo.ui, "checkbox", consent);
    demo.ui.space("button", "Import history");
    demo.ui.until("the refusal", |app| {
        app.features.devices.import.failure.is_some()
    });
    demo.ui.until_focused("Import history");
    demo.ui.until_in_sight();
}

#[test]
fn a_retried_invitation_ended_elsewhere_is_in_doubt() {
    use crate::recovery::{Act, tapped};
    let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
    devices(&mut a);
    let first = invite(&mut a);
    let mut b = device();
    devices(&mut b);
    join(&mut b, &first);
    a.until("the new device", |app| peers(app) == 2);
    let peer = id(&mut b);
    tap.set("device.invite", Act::LoseReply);
    press(&mut a, "button", "Create invitation");
    a.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    a.call(
        "device.revoke",
        json!({"requestId": "other-window", "deviceId": peer}),
    );
    a.until("the removal by sync", |app| peers(app) == 1);
    press(&mut a, "button", "Retry same request");
    a.until("the answer", |app| app.unresolved.is_empty());
    a.settle();
    assert!(code(a.app()).is_some());
    assert!(a.tree().contains("A device was removed. If"));
}

#[test]
fn an_invitation_ends_with_the_address_it_names() {
    let mut a = device();
    devices(&mut a);
    invite(&mut a);
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap().to_string();
    drop(free);
    a.server.reopen(&["--peer-bind", &address]);
    let api = a.tokio.block_on(a.server.owner()).unwrap();
    a.act(move |app| app.connected(api));
    a.until("the stream", |app| app.live);
    devices(&mut a);
    a.settle();
    a.until("the end", |app| code(app).is_none());
    let mut notices = a.app().notices.iter();
    assert!(notices.any(|notice| notice.text.contains("address changed")));
}

#[test]
fn an_invitation_retried_from_another_page_is_in_doubt_after_a_removal() {
    use crate::recovery::{Act, tapped};
    let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
    devices(&mut a);
    let first = invite(&mut a);
    let mut b = device();
    devices(&mut b);
    join(&mut b, &first);
    a.until("the new device", |app| peers(app) == 2);
    let peer = id(&mut b);
    tap.set("device.invite", Act::LoseReply);
    press(&mut a, "button", "Create invitation");
    a.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    let (url, token) = (tap.url.clone(), a.server.token.clone().into());
    let dir = a.server.dir.path().to_owned();
    let api = a
        .tokio
        .block_on(connect_direct(&url, token, None, Some(&dir)))
        .unwrap();
    a.act(move |app| app.connected(api));
    a.until("the stream", |app| app.live);
    assert!(a.app().route == Route::New);
    press(&mut a, "button", "Retry same request");
    a.until("the answer", |app| app.unresolved.is_empty());
    devices(&mut a);
    assert!(a.tree().contains("Invitation ready"));
    a.call(
        "device.revoke",
        json!({"requestId": "other-window", "deviceId": peer}),
    );
    a.until("the removal by sync", |app| peers(app) == 1);
    a.settle();
    assert!(a.tree().contains("A device was removed. If"));
}

#[test]
fn an_invitations_buttons_are_in_sight_in_a_small_window() {
    let mut a = device();
    a.resize(900.0, 540.0);
    devices(&mut a);
    a.space("button", "Create invitation");
    a.until_focused("Copy code");
    a.until_in_sight();
    a.space("button", "Show code");
    a.until_focused("Hide code");
    a.until_in_sight();
}

/// Forward datagrams between whoever writes to it and `to`.
fn udp_relay(to: std::net::SocketAddr) -> std::net::SocketAddr {
    let front = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let back = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let at = front.local_addr().unwrap();
    let peer = std::sync::Arc::new(std::sync::Mutex::new(None));
    let (front2, back2, peer2) = (
        front.try_clone().unwrap(),
        back.try_clone().unwrap(),
        peer.clone(),
    );
    std::thread::spawn(move || {
        let mut buf = [0; 65536];
        while let Ok((n, from)) = front.recv_from(&mut buf) {
            *peer.lock().unwrap() = Some(from);
            let _ = back.send_to(&buf[..n], to);
        }
    });
    std::thread::spawn(move || {
        let mut buf = [0; 65536];
        while let Ok((n, _)) = back2.recv_from(&mut buf) {
            if let Some(peer) = *peer2.lock().unwrap() {
                let _ = front2.send_to(&buf[..n], peer);
            }
        }
    });
    at
}

/// The founder admits the device, but its welcome is no use to the joiner.
#[test]
fn a_code_used_after_a_lost_welcome_is_in_doubt() {
    let (mut a, mut b) = (device(), device());
    devices(&mut a);
    devices(&mut b);
    let code = invite(&mut a);
    let mut parts: Vec<String> = code.split(':').map(str::to_owned).collect();
    let to = format!("{}:{}", parts[3], parts[4]).parse().unwrap();
    let at = udp_relay(to);
    parts[4] = at.port().to_string();
    join(&mut b, &parts.join(":"));
    b.until("the failure", |app| {
        app.features.devices.pairing.join_failure.is_some()
    });
    a.until("the new device", |app| peers(app) == 2);
    assert_eq!(peers(b.app()), 1);
    // The advice on screen: ask for a new invitation.
    let again = invite(&mut a);
    join(&mut b, &again);
    b.until("both devices", |app| peers(app) == 2);
    a.act(super::pairing::load);
    a.pause();
    // Contact proves the founder's list was read again after the second join.
    let start = Instant::now();
    while !a.tree().contains("In contact") {
        assert!(start.elapsed() < Duration::from_secs(20), "{}", a.tree());
        std::thread::sleep(Duration::from_millis(250));
        a.act(super::pairing::load);
    }
    a.until_says("in contact now. If it used this code");
}

/// Remove a device by keyboard while an invitation is on screen.
#[test]
fn focus_after_a_removal() {
    use crate::recovery::{Act, tapped};
    for lose in [false, true] {
        let (mut a, tap) = tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
        a.rt().poll = crate::shell::spec().poll;
        a.resize(760.0, 480.0);
        devices(&mut a);
        let first = invite(&mut a);
        let mut b = device();
        devices(&mut b);
        join(&mut b, &first);
        a.until("the new device", |app| peers(app) == 2);
        invite(&mut a);
        let peer = id(&mut b);
        if lose {
            tap.set("device.revoke", Act::LoseReply);
        }
        a.act(|app| app.notices.clear());
        a.space("button", &format!("Remove Device {}", &peer[..8]));
        a.pause();
        a.snap(&format!("remove-ask-{lose}"));
        a.space("button", "Remove device");
        a.until("the answer", |app| {
            app.features.devices.pairing.removing.is_none()
        });
        a.pause();
        a.pause();
        println!("P26 lost={lose} focus {:?}", a.focused());
        let place = if lose { "Devices" } else { "Create invitation" };
        assert_eq!(a.focused(), place);
    }
}

fn tapped_window() -> (Ui, crate::recovery::Tap) {
    let (mut a, tap) = crate::recovery::tapped(Server::with(&["--peer-bind", "127.0.0.1:0"]));
    a.rt().poll = crate::shell::spec().poll;
    devices(&mut a);
    (a, tap)
}

#[test]
fn an_invitation_that_fails_keeps_focus() {
    for replace in [false, true] {
        for act in [
            crate::recovery::Act::LoseRequest,
            crate::recovery::Act::LoseReply,
        ] {
            let (mut a, tap) = tapped_window();
            if replace {
                a.space("button", "Create invitation");
                a.until_focused("Copy code");
            }
            tap.set("device.invite", act);
            a.space(
                "button",
                if replace {
                    "Replace"
                } else {
                    "Create invitation"
                },
            );
            a.until("the answer", |app| !app.features.devices.pairing.inviting);
            a.pause();
            a.settle();
            a.snap(&format!("invite-{replace}"));
            assert!(!a.focused().is_empty(), "replace {replace}");
        }
    }
}

#[test]
fn doubt_about_a_code_keeps_focus() {
    let mut a = device();
    devices(&mut a);
    let first = invite(&mut a);
    let mut b = device();
    devices(&mut b);
    join(&mut b, &first);
    a.until("the new device", |app| peers(app) == 2);
    a.act(|app| app.notices.clear());
    a.space("button", "Create invitation");
    a.until_focused("Copy code");
    let peer = id(&mut b);
    a.call(
        "device.revoke",
        json!({"requestId": "other-window", "deviceId": peer}),
    );
    a.until("the removal by sync", |app| peers(app) == 1);
    a.pause();
    a.snap("doubt");
    assert_eq!(a.focused(), "Copy code");
}

#[test]
fn a_session_that_changed_keeps_focus() {
    let mut demo = Demo::new();
    demo.codex(&[]);
    demo.ui.resize(760.0, 480.0);
    demo.preview("one.jsonl");
    let consent = "I’ve read this text and it’s fine to share";
    press(&mut demo.ui, "checkbox", consent);
    demo.codex(&[event("agent_message", "One more thing.")]);
    demo.ui.space("button", "Import history");
    demo.ui.until("the new review", |app| {
        app.features.devices.import.changed && app.features.devices.import.review.is_some()
    });
    demo.ui.pause();
    demo.ui.settle();
    demo.ui.snap("import-changed");
    assert_eq!(demo.ui.focused(), "Preview again");
    demo.ui.tabs_in_sight();
}
