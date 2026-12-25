//! Real shells on a real server, driven by pressing real controls.

use super::{
    draw, input, keys, lines,
    screen::{Screen, Size},
    session::Gap,
};
use crate::{App, Pane, testing::Ui};
use alacritty_terminal::term::TermMode;
use lil_rune_core::{
    Api, connect_direct, fresh_id, model,
    protocol::{
        Bind, Register,
        methods::{PROJECT_BIND, PROJECT_REGISTER},
    },
    testing::{LossyProxy, Managed, Server},
};
use rune::{Color, Ime, Key, KeyEvent, Mods, Shape, WheelEvent};
use rune_kit::shell::PaneState;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const NONE: Mods = Mods::NONE;
const CTRL: Mods = Mods { ctrl: true, ..NONE };
const CMD: Mods = Mods {
    cmd: true,
    logo: true,
    ..NONE
};

// Arranging

/// Start a conversation and open the Terminal panel beside it.
fn beside(ui: &mut Ui, project: Option<&str>) -> String {
    beside_at(ui, project, json!({"kind": "local"}), "none")
}

fn beside_at(ui: &mut Ui, project: Option<&str>, location: Value, access: &str) -> String {
    let started = ui.call(
        "thread.start",
        json!({
            "requestId": fresh_id(), "projectId": project, "location": location,
            "agent": "fake", "access": access, "prompt": "hello",
        }),
    );
    let thread = started["threadId"].as_str().unwrap().to_owned();
    reload(ui);
    let id = thread.clone();
    ui.act(move |app| {
        app.inspector = PaneState::new(600.0).range(320.0, 900.0);
        app.pane = Pane::Terminal;
        app.open_thread(id);
    });
    thread
}

#[track_caller]
fn until_text(ui: &mut Ui, words: &str) {
    let start = Instant::now();
    while !ui.tree().contains(words) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for “{words}”\n{}",
            ui.tree()
        );
        std::thread::sleep(Duration::from_millis(10));
        ui.settle();
    }
}

/// The sidebar owns these lists. Load them here so this feature stands alone.
fn reload(ui: &mut Ui) {
    let threads = ui.call("thread.list", json!({"includeArchived": true}));
    let threads = model::read::<model::Threads>(&threads).unwrap().threads;
    let projects = ui.call("project.list", json!({}));
    let projects = serde_json::from_value(projects["projects"].clone()).unwrap();
    ui.act(move |app| {
        app.shared.threads = threads;
        app.shared.projects = projects;
    });
}

/// A window with one open shell that has printed its prompt.
fn shell() -> (Ui, String, PathBuf) {
    shell_in(Ui::start())
}

fn shell_in(mut ui: Ui) -> (Ui, String, PathBuf) {
    ui.rt().window_focus(true);
    let project = ui.project("app");
    beside(&mut ui, Some(&project));
    ui.press("button", "Open terminal");
    until(&mut ui, "the prompt", |app| text(app).starts_with("$"));
    assert!(fits(ui.app()), "the shell started at another size");
    let folder = ui.server.dir.path().canonicalize().unwrap().join("app");
    (ui, project, folder)
}

/// Check a screen once it has stopped moving, when targets have their real size.
#[track_caller]
fn audit(ui: &mut Ui) {
    for _ in 0..60 {
        ui.rt().frame(1.0 / 60.0);
    }
    ui.audit();
}

/// Like `Ui::until`, but says what the terminal showed when it gives up.
#[track_caller]
fn until(ui: &mut Ui, what: &str, ready: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !ready(ui.app()) {
        let app = ui.app();
        let state = &app.features.terminal;
        let session = state.current().map(|(_, session)| {
            let failure = session.failure.is_some();
            (session.held.is_some(), failure, session.shell.running)
        });
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "never saw {what}: refused {:?}, focused {}, (held, failed, running) {session:?}, in:\n{}",
            state.refused,
            state.focused,
            text(app).trim_end(),
        );
        ui.settle();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The program, the screen and the panel agree on the size.
fn fits(app: &App) -> bool {
    let state = &app.features.terminal;
    let (_, session) = state.current().unwrap();
    Some(session.shell.size()) == state.size && state.size == Some(session.screen.size())
}

fn text(app: &App) -> String {
    let current = app.features.terminal.current();
    current.map_or_else(String::new, |(_, session)| session.screen.text())
}

fn id(ui: &mut Ui) -> String {
    ui.app().features.terminal.selected.clone().unwrap()
}

fn mode(app: &App) -> TermMode {
    app.features.terminal.current().unwrap().1.screen.mode()
}

fn key(ui: &mut Ui, key: Key, mods: Mods) {
    ui.rt().key(KeyEvent { key, mods });
    ui.settle();
}

fn write(ui: &mut Ui, words: &str) {
    for letter in words.chars() {
        ui.rt().key(KeyEvent {
            key: Key::Text(letter.into()),
            mods: NONE,
        });
    }
    ui.settle();
}

fn run(ui: &mut Ui, command: &str) {
    write(ui, command);
    key(ui, Key::Enter, NONE);
}

/// Run a command and wait for a line of its output, not its echo.
#[track_caller]
fn expect(ui: &mut Ui, command: &str, line: &str) {
    run(ui, command);
    until(ui, line, |app| shows(app, line));
}

/// Whether some line on screen is exactly this.
fn shows(app: &App, line: &str) -> bool {
    text(app).lines().any(|shown| shown.trim_end() == line)
}

fn copied(ui: &mut Ui) -> Option<String> {
    let write = ui.rt().take_copy_request()?;
    Some(write.content().text().to_owned())
}

/// While drawing pictures, the driver keeps the clipboard to itself.
fn drawn() -> bool {
    std::env::var_os("LIL_RUNE_SNAP").is_some()
}

/// Press ⌘V with this on the clipboard.
fn paste(ui: &mut Ui, words: &str) {
    if drawn() {
        let (id, words) = (id(ui), words.to_owned());
        return ui.act(move |app| input::pasted(app, &id, &words));
    }
    key(ui, Key::Command('v'), CMD);
    let asked = ui.rt().take_clipboard_read_requests();
    assert_eq!(asked.len(), 1, "one press reads the clipboard once");
    let content = rune::ClipboardContent::new(words);
    assert!(ui.rt().complete_clipboard_read(asked[0].id, content));
    ui.settle();
}

fn alive(pid: &str) -> bool {
    let out = Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", pid])
        .output();
    !out.unwrap().stdout.is_empty()
}

#[track_caller]
fn dies(pid: &str) {
    let start = Instant::now();
    while alive(pid) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "process {pid} outlived its terminal"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The shell's own process ID.
fn pid(ui: &mut Ui) -> String {
    run(ui, "echo pid=$$.");
    until(ui, "the process ID", |app| found(app).is_some());
    found(ui.app()).unwrap()
}

fn found(app: &App) -> Option<String> {
    let text = text(app);
    let line = text.lines().find(|line| line.starts_with("pid="))?;
    let pid = line.trim_start_matches("pid=").trim_end();
    Some(pid.strip_suffix('.')?.to_owned())
}

fn attempts(ui: &mut Ui, method: &str) -> usize {
    let api = ui.app().api.clone().unwrap();
    api.log()
        .iter()
        .filter(|call| call.method == method)
        .count()
}

fn terminals(ui: &Ui) -> Vec<Value> {
    ui.call("terminal.list", json!({"projectId": null}))["terminals"]
        .as_array()
        .unwrap()
        .clone()
}

// Before a shell

#[test]
fn the_first_shell_needs_consent_for_this_project_and_connection() {
    let mut ui = Ui::start();
    let (first, second) = (ui.project("first"), ui.project("second"));
    beside(&mut ui, Some(&first));
    ui.until_shown("button", "Open terminal");
    let tree = ui.tree();
    assert!(tree.contains("full access"), "{tree}");
    assert!(terminals(&ui).is_empty(), "nothing opens before consent");
    audit(&mut ui);
    ui.snap("terminal-consent");

    ui.press("button", "Open terminal");
    until(&mut ui, "the prompt", |app| text(app).starts_with("$"));
    assert!(ui.sent("terminal.open") && ui.sent("terminal.list") && ui.sent("terminal.read"));
    audit(&mut ui);

    // Another project asks again.
    beside(&mut ui, Some(&second));
    ui.until_shown("button", "Open terminal");
    assert_eq!(terminals(&ui).len(), 1);

    // So does the same project after reconnecting.
    let api = ui.tokio.block_on(ui.server.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    until(&mut ui, "the refresh stream", |app| app.live);
    beside(&mut ui, Some(&first));
    ui.until_shown("button", "Open terminal");
    let reads = attempts(&mut ui, "terminal.read");
    let lists = attempts(&mut ui, "terminal.list");
    std::thread::sleep(Duration::from_millis(150));
    ui.settle();
    assert_eq!(attempts(&mut ui, "terminal.read"), reads);
    assert_eq!(
        attempts(&mut ui, "terminal.list"),
        lists,
        "even listing takes a token that can open shells"
    );
    ui.press("button", "Open terminal");
    until(&mut ui, "the old prompt", |app| text(app).starts_with("$"));
    assert_eq!(terminals(&ui).len(), 1, "showing doesn't open another");
}

#[test]
fn an_untrusted_project_cannot_open_a_shell() {
    let mut ui = Ui::start();
    let path = ui.server.repository("plain");
    let made = ui.call(
        "project.register",
        json!({"requestId": fresh_id(), "path": path, "name": "plain", "trusted": false}),
    );
    let project = made["projectId"].as_str().unwrap().to_owned();
    beside(&mut ui, Some(&project));
    ui.until_shown("button", "Open project settings");
    assert!(ui.tree().contains("isn’t trusted"));
    assert!(!ui.shows("button", "Open terminal"));
    audit(&mut ui);
    ui.snap("terminal-untrusted");
    ui.press("button", "Open project settings");
    assert_eq!(attempts(&mut ui, "terminal.open"), 0);
}

#[test]
fn a_conversation_without_a_project_has_no_terminal() {
    let mut ui = Ui::start();
    beside(&mut ui, None);
    until_text(&mut ui, "No project");
    audit(&mut ui);
}

#[test]
fn a_token_without_terminal_scope_never_asks_for_one() {
    let mut ui = Ui::with(Server::start(), |server| {
        Box::pin(server.scoped(&["read"], None))
    });
    let project = ui.project("app");
    beside(&mut ui, Some(&project));
    until_text(&mut ui, "No terminal access");
    audit(&mut ui);
    ui.snap("terminal-no-access");
    for method in super::METHODS {
        assert_eq!(attempts(&mut ui, method), 0, "{method}");
    }
}

#[test]
fn a_terminal_token_sees_only_its_own_shells() {
    let server = Server::start();
    let mut ui = Ui::with(server, |server| {
        Box::pin(async move {
            let path = server.repository("app");
            let project = server
                .call(
                    "project.register",
                    json!({"requestId": fresh_id(), "path": path, "name": "app", "trusted": true}),
                )
                .await;
            let issued = server
                .call(
                    "client.issue",
                    json!({
                        "requestId": fresh_id(), "scopes": ["read", "terminal"],
                        "projectId": project["projectId"], "allowHostShell": true,
                    }),
                )
                .await;
            let token = Zeroizing::new(issued["token"].as_str().unwrap().to_owned());
            connect_direct(&server.url, token, None, Some(server.dir.path())).await
        })
    });
    let projects = ui.call("project.list", json!({}));
    let project = projects["projects"][0]["projectId"]
        .as_str()
        .unwrap()
        .to_owned();
    ui.call(
        "terminal.open",
        json!({"requestId": fresh_id(), "projectId": project, "threadId": null, "columns": 80, "rows": 24}),
    );
    beside(&mut ui, Some(&project));
    // The owner's shell isn't offered.
    ui.press("button", "Open terminal");
    until(&mut ui, "the prompt", |app| text(app).starts_with("$"));
    assert_eq!(ui.app().features.terminal.shells.len(), 1);
    expect(&mut ui, "echo $((40+2))", "42");
}

// A real shell

#[test]
fn a_shell_echoes_draws_colors_and_exits_with_its_code() {
    let (mut ui, _, folder) = shell();
    expect(&mut ui, "echo $((40+2))", "42");
    expect(&mut ui, "pwd", folder.to_str().unwrap());
    run(
        &mut ui,
        r"printf '\033[31mred\033[0m \033[38;5;208morange\033[0m \033[38;2;1;200;3mtrue\033[0m \033[1;4;7mloud\033[0m\n'",
    );
    until(&mut ui, "the colors", |app| {
        shows(app, "red orange true loud")
    });
    run(
        &mut ui,
        r"printf '\345\256\275 e\314\201 \342\224\214\342\224\200\342\224\220\n'",
    );
    until(&mut ui, "wide characters", |app| {
        shows(app, "宽 e\u{301} ┌─┐")
    });
    audit(&mut ui);
    ui.snap("terminal-shell");

    run(&mut ui, "exit 3");
    until(&mut ui, "the exit", |app| {
        let (_, session) = app.features.terminal.current().unwrap();
        !session.shell.running
    });
    assert!(ui.tree().contains("Exited with code 3"));
    audit(&mut ui);
    ui.snap("terminal-exited");
    let sent = attempts(&mut ui, "terminal.input");
    write(&mut ui, "nobody");
    assert_eq!(attempts(&mut ui, "terminal.input"), sent);

    // Nothing left to read, so nothing asks.
    let reads = attempts(&mut ui, "terminal.read");
    std::thread::sleep(Duration::from_millis(700));
    ui.settle();
    assert_eq!(attempts(&mut ui, "terminal.read"), reads);

    // An ended shell closes without a question.
    ui.press("button", "Close Terminal 1");
    until(&mut ui, "the empty panel", |app| {
        app.features.terminal.shells.is_empty()
    });
    assert!(ui.app().confirm.is_none() && terminals(&ui).is_empty());
    assert!(ui.sent("terminal.close"));
    ui.until_shown("button", "New terminal");
    audit(&mut ui);
}

#[test]
fn a_shell_stopped_by_a_signal_says_so() {
    let (mut ui, ..) = shell();
    run(&mut ui, "kill -9 $$");
    until(&mut ui, "the signal", |app| {
        let shell = &app.features.terminal.current().unwrap().1.shell;
        !shell.running
    });
    let tree = ui.tree();
    assert!(tree.contains("signal 9") || tree.contains("code"), "{tree}");
}

#[test]
fn full_screen_programs_take_over_and_give_the_screen_back() {
    let (mut ui, _, folder) = shell();
    let body: String = (1..=300).map(|n| format!("line {n}\n")).collect();
    std::fs::write(folder.join("long.txt"), body).unwrap();
    run(&mut ui, "less long.txt");
    until(&mut ui, "less", |app| {
        mode(app).contains(TermMode::ALT_SCREEN) && text(app).contains("line 1\n")
    });
    ui.snap("terminal-less");
    write(&mut ui, "G");
    until(&mut ui, "the end", |app| text(app).contains("line 300"));
    write(&mut ui, "g");
    until(&mut ui, "the start", |app| {
        text(app).starts_with("line 1\n")
    });
    key(&mut ui, Key::Down, NONE);
    until(&mut ui, "one line down", |app| {
        text(app).starts_with("line 2\n")
    });
    // The wheel moves the program, not the scrollback.
    let (x, y) = middle(&mut ui);
    let mut wheel = WheelEvent::default();
    (wheel.x, wheel.y, wheel.dy, wheel.precise) = (x, y, -60.0, true);
    ui.rt().wheel_event(wheel);
    until(&mut ui, "the wheel", |app| {
        !text(app).starts_with("line 2\n")
    });

    // Closing now would stop a program that may hold unsaved work.
    ui.press("button", "Close Terminal 1");
    let ask = ui.app().confirm.as_ref().unwrap();
    assert!(ask.body.contains("full-screen program"));
    ui.press("button", "Cancel");
    let id = id(&mut ui);
    ui.act(move |app| super::select(app, &id));
    focus(&mut ui);
    write(&mut ui, "q");
    until(&mut ui, "the shell again", |app| {
        !mode(app).contains(TermMode::ALT_SCREEN)
    });

    run(&mut ui, "vi -u NONE note.txt");
    until(&mut ui, "vi", |app| {
        mode(app).contains(TermMode::ALT_SCREEN) && text(app).contains("~")
    });
    write(&mut ui, "ihello from vi");
    key(&mut ui, Key::Escape, NONE);
    until(&mut ui, "the words", |app| {
        text(app).starts_with("hello from vi")
    });
    ui.snap("terminal-vi");
    run(&mut ui, ":wq");
    until(&mut ui, "the shell once more", |app| {
        !mode(app).contains(TermMode::ALT_SCREEN)
    });
    let saved = std::fs::read_to_string(folder.join("note.txt")).unwrap();
    assert_eq!(saved, "hello from vi\n");
}

fn middle(ui: &mut Ui) -> (f32, f32) {
    let key = format!("term-screen-{}", id(ui));
    ui.rt().find(&key).unwrap()
}

fn focus(ui: &mut Ui) {
    let (x, y) = middle(ui);
    ui.rt().pointer_down(x, y);
    ui.rt().pointer_up(x, y);
    ui.settle();
    assert!(ui.app().features.terminal.focused);
}

#[test]
fn the_program_learns_the_panels_size() {
    let (mut ui, ..) = shell();
    let before = ui.app().features.terminal.size.unwrap();
    expect(
        &mut ui,
        "stty size",
        &format!("{} {}", before.rows, before.columns),
    );
    let already = attempts(&mut ui, "terminal.resize");
    assert_eq!(already, 0, "opening needs no resize");

    // Dragging the edge passes through many widths. Each resize waits for the
    // edge to rest, which a busy computer can take for the end of the drag.
    let start = std::time::Instant::now();
    for width in [610.0, 640.0, 680.0, 720.0, 760.0, 800.0] {
        ui.act(move |app| app.inspector = PaneState::new(width).range(320.0, 900.0));
        for _ in 0..6 {
            ui.rt().frame(1.0 / 60.0);
        }
    }
    let rests = start.elapsed().as_millis() / 120;
    until(&mut ui, "the new fit", |app| {
        app.features.terminal.size.unwrap().columns > before.columns && fits(app)
    });
    assert!(ui.sent("terminal.resize"));
    let sent = attempts(&mut ui, "terminal.resize") - already;
    assert!(sent as u128 <= 2 + rests, "{sent} resizes, {rests} rests");
    let after = ui.app().features.terminal.size.unwrap();
    expect(
        &mut ui,
        "stty size",
        &format!("{} {}", after.rows, after.columns),
    );
}

#[test]
fn fast_output_arrives_whole() {
    let (mut ui, ..) = shell();
    // Less than the server keeps, so every line must be there in order.
    run(
        &mut ui,
        "i=0; while [ $i -lt 4000 ]; do i=$((i+1)); echo row $i; done; echo finished",
    );
    until(&mut ui, "the end", |app| shows(app, "finished"));
    let (_, session) = ui.app().features.terminal.current().unwrap();
    assert_eq!(session.gap, None);
    let term = &session.screen.term;
    use alacritty_terminal::{
        grid::Dimensions,
        index::{Column, Point},
    };
    let whole = term.bounds_to_string(
        Point::new(term.topmost_line(), Column(0)),
        Point::new(term.bottommost_line(), term.last_column()),
    );
    let rows: Vec<usize> = whole
        .lines()
        .filter_map(|line| line.trim_end().strip_prefix("row ")?.parse().ok())
        .collect();
    assert_eq!(rows, (1..=4000).collect::<Vec<_>>());
}

#[test]
fn lost_output_is_reported_not_hidden() {
    let (mut ui, ..) = shell();
    let id = id(&mut ui);
    ui.act(|app| app.inspector.set_open(false));
    ui.settle();
    let reads = attempts(&mut ui, "terminal.read");
    let send = |ui: &Ui, words: &str| {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(words);
        ui.call(
            "terminal.input",
            json!({"requestId": fresh_id(), "terminalId": id, "dataBase64": data}),
        );
    };
    send(&ui, "yes abcdefgh | head -c 600000; echo; echo caught up\n");
    let start = Instant::now();
    loop {
        let list = terminals(&ui);
        if list[0]["cursor"].as_u64().unwrap() > 600_000 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    ui.settle();
    let hidden = attempts(&mut ui, "terminal.read") - reads;
    assert!(hidden <= 1, "a hidden terminal read {hidden} times");

    // The window's own shortcut only moves the panel.
    ui.act(|app| app.inspector.set_open(true));
    until(&mut ui, "the rest", |app| shows(app, "caught up"));
    let (_, session) = ui.app().features.terminal.current().unwrap();
    assert_eq!(session.gap, Some(Gap::Skipped));
    assert!(ui.tree().contains("Some output is missing"));
    audit(&mut ui);
    ui.snap("terminal-skipped");

    // A new view of the same shell starts from what's left.
    let again = id.clone();
    ui.act(move |app| super::session::reload(app, &again));
    until(&mut ui, "the replay", |app| shows(app, "caught up"));
    let (_, session) = ui.app().features.terminal.current().unwrap();
    assert_eq!(session.gap, Some(Gap::Before));
}

#[test]
fn an_idle_shell_is_read_less_and_less() {
    let (mut ui, ..) = shell();
    let rest = |ui: &mut Ui, time: u64| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(time) {
            ui.settle();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    rest(&mut ui, 1500);
    let before = attempts(&mut ui, "terminal.read");
    rest(&mut ui, 1500);
    let reads = attempts(&mut ui, "terminal.read") - before;
    assert!(
        (1..=4).contains(&reads),
        "{reads} idle reads in 1.5 seconds"
    );
    // And it's quick again as soon as someone types.
    let start = Instant::now();
    expect(&mut ui, "echo $((6*7))", "42");
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn binary_output_stays_inside_the_grid() {
    let (mut ui, ..) = shell();
    run(
        &mut ui,
        r"printf '\377\376\000\200\033]52;c;c3RvbGVu\007\033]0;title\007\033]8;;http://127.0.0.1:1/\033\\link\033]8;;\033\\\n'",
    );
    run(
        &mut ui,
        "head -c 20000 /dev/urandom | tr -d '\\033\\233\\217\\016'",
    );
    run(&mut ui, "");
    run(&mut ui, "stty sane");
    expect(&mut ui, "echo $((40+2))", "42");
    assert!(copied(&mut ui).is_none(), "output reached the clipboard");
    assert!(ui.app().notices.is_empty() && ui.app().confirm.is_none());
}

#[test]
fn queries_are_answered_only_when_asked_to() {
    let (mut ui, _, folder) = shell();
    let sent = attempts(&mut ui, "terminal.input");
    let file = folder.join("query");
    std::fs::write(&file, "\x1b[c\x1b[6n").unwrap();
    let id = id(&mut ui);
    let look = json!({"requestId": fresh_id(), "terminalId": id, "dataBase64": "Y2F0IHF1ZXJ5OyBlY2hvIHNob3duCg=="});
    ui.call("terminal.input", look);
    until(&mut ui, "the file", |app| text(app).contains("\nshown"));
    assert_eq!(
        attempts(&mut ui, "terminal.input"),
        sent,
        "output typed something"
    );

    ui.press("button", "Terminal actions");
    audit(&mut ui);
    ui.snap("terminal-menu");
    ui.press("menuitemcheckbox", "Answer program queries");
    let look = json!({"requestId": fresh_id(), "terminalId": id, "dataBase64": "Y2F0IHF1ZXJ5Cg=="});
    ui.call("terminal.input", look);
    let start = Instant::now();
    while attempts(&mut ui, "terminal.input") == sent {
        assert!(start.elapsed() < Duration::from_secs(5), "never answered");
        ui.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
}

// Closing

#[test]
fn closing_a_running_shell_asks_and_leaves_no_process() {
    let (mut ui, ..) = shell();
    let shell = pid(&mut ui);
    run(&mut ui, "sleep 300 & echo job=$! .");
    let job = |app: &App| {
        let text = text(app);
        let line = text.lines().find(|line| line.starts_with("job="))?;
        Some(
            line.trim_end()
                .strip_prefix("job=")?
                .strip_suffix(" .")?
                .to_owned(),
        )
    };
    until(&mut ui, "the job", |app| job(app).is_some());
    let job = job(ui.app()).unwrap();
    assert!(alive(&shell) && alive(&job));

    ui.press("button", "Close Terminal 1");
    assert!(ui.tree().contains("still running"));
    ui.snap("terminal-close");
    ui.press("button", "Cancel");
    assert!(alive(&shell));
    ui.press("button", "Close Terminal 1");
    ui.press("button", "Close terminal");
    until(&mut ui, "the close", |app| {
        app.features.terminal.shells.is_empty()
    });
    dies(&shell);
    dies(&job);
}

#[test]
fn stopping_the_server_ends_its_shells() {
    let (mut ui, ..) = shell();
    let shell = pid(&mut ui);
    assert!(alive(&shell));
    ui.server.stop();
    dies(&shell);
    until(&mut ui, "the failure", |app| {
        app.features.terminal.current().unwrap().1.failure.is_some()
    });
    // The banner says it once, for every panel.
    until(&mut ui, "the banner", |app| app.stream_failure.is_some());
    assert!(ui.tree().contains("Reconnecting"));
    assert!(!ui.tree().contains("Trying again by itself"));
    audit(&mut ui);
}

#[test]
fn tabs_show_this_project_and_follow_changes_made_elsewhere() {
    let (mut ui, project, folder) = shell();
    let first = id(&mut ui);
    expect(&mut ui, "echo $((1+1))", "2");
    ui.press("button", "New terminal");
    until(&mut ui, "a second shell", |app| {
        app.features.terminal.shells.len() == 2 && text(app).starts_with("$")
    });
    let second = id(&mut ui);
    assert_ne!(first, second);
    write(&mut ui, "true");
    until(&mut ui, "typing goes to the new one", |app| {
        text(app).contains("$ true")
    });

    // One opened in the project itself, by something else.
    let other = ui.call(
        "terminal.open",
        json!({"requestId": fresh_id(), "projectId": project, "threadId": null, "columns": 80, "rows": 24}),
    );
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    ui.until_shown("tab", "Terminal 3");
    audit(&mut ui);
    ui.snap("terminal-tabs");
    ui.press("tab", "Terminal 3");
    // It was opened at another size. A resize in the middle of a command makes
    // the shell draw its line again.
    until(&mut ui, "its prompt", |app| {
        text(app).starts_with("$") && fits(app)
    });
    assert!(ui.tree().contains("Project folder"));
    expect(&mut ui, "pwd", folder.to_str().unwrap());
    ui.call(
        "terminal.close",
        json!({"requestId": fresh_id(), "terminalId": other["terminalId"]}),
    );
    until(&mut ui, "the loss", |app| {
        app.features.terminal.shells.len() == 2
    });
    ui.press("tab", "Terminal 1");
    // Its scrollback was kept.
    until(&mut ui, "the first screen", |app| shows(app, "2"));
}

#[test]
fn a_conversation_with_its_own_checkout_gets_shells_there() {
    let mut ui = Ui::start();
    let project = ui.project("app");
    let place = json!({"kind": "newWorktree", "base": "HEAD"});
    let thread = beside_at(&mut ui, Some(&project), place, "read");
    // The first turn makes the checkout.
    let start = Instant::now();
    loop {
        let read = ui.call("thread.read", json!({"threadId": thread}));
        if read["thread"]["status"] == "completed" {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    reload(&mut ui);
    let path = ui.app().thread().unwrap().path.clone().unwrap();
    ui.rt().window_focus(true);
    ui.press("button", "Open terminal");
    until(&mut ui, "the prompt", |app| text(app).starts_with("$"));
    assert_eq!(terminals(&ui)[0]["threadId"], json!(thread));
    assert!(ui.tree().contains("This conversation’s folder"));
    let name = path.rsplit('/').next().unwrap().to_owned();
    expect(&mut ui, "basename \"$PWD\"", &name);

    // Beside another conversation it's still reachable, and says whose it is.
    beside(&mut ui, Some(&project));
    until(&mut ui, "the same shell", |app| {
        text(app).contains("basename")
    });
    ui.rt().frame(1.0 / 60.0);
    assert!(ui.tree().contains("Another conversation’s folder"));
}

// Input

#[test]
fn window_shortcuts_pass_through_and_the_rest_reaches_the_program() {
    let (mut ui, ..) = shell();
    let sent = attempts(&mut ui, "terminal.input");
    let mods = Mods { alt: true, ..CMD };
    key(&mut ui, Key::Command('i'), mods);
    assert!(!ui.app().inspector.is_open());
    assert_eq!(attempts(&mut ui, "terminal.input"), sent);
    key(&mut ui, Key::Command('i'), mods);
    assert!(ui.app().inspector.is_open());
    focus(&mut ui);

    // Control C interrupts, Control D ends, Tab stays, Control Tab leaves.
    run(&mut ui, "sh -c 'echo ready; exec sleep 300'");
    until(&mut ui, "the command", |app| shows(app, "ready"));
    key(&mut ui, Key::Text("c".into()), CTRL);
    expect(&mut ui, "echo $((40+2))", "42");
    key(&mut ui, Key::Tab, NONE);
    assert!(ui.app().features.terminal.focused);
    key(&mut ui, Key::Tab, CTRL);
    assert!(!ui.app().features.terminal.focused);
    focus(&mut ui);
    key(&mut ui, Key::Text("u".into()), CTRL);
    key(&mut ui, Key::Text("d".into()), CTRL);
    until(&mut ui, "the end of input", |app| {
        !app.features.terminal.current().unwrap().1.shell.running
    });
    focus(&mut ui);
    key(&mut ui, Key::Command('n'), CMD);
    assert_eq!(ui.app().route, crate::Route::New);
}

#[test]
fn typing_keeps_its_order_and_travels_in_batches() {
    let (mut ui, _, folder) = shell();
    let sent = attempts(&mut ui, "terminal.input");
    let words: String = (0..400)
        .map(|n| char::from(b'a' + (n % 26) as u8))
        .collect();
    write(&mut ui, "printf %s ");
    write(&mut ui, &words);
    run(&mut ui, " > typed");
    let file = folder.join("typed");
    let start = Instant::now();
    while std::fs::read_to_string(&file).unwrap_or_default() != words {
        assert!(start.elapsed() < Duration::from_secs(10));
        ui.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    let used = attempts(&mut ui, "terminal.input") - sent;
    assert!(used < 60, "{used} requests for 418 keys");
}

#[test]
fn an_input_method_composes_at_the_caret() {
    let (mut ui, ..) = shell();
    let ime = |ui: &mut Ui, event: Ime| {
        ui.rt().update(move |app, tx| {
            assert!(input::on_ime(app, &event, tx));
        });
        ui.settle();
    };
    // The server's shell has no UTF-8 locale and reads these bytes as Meta
    // keys, so type them into a program that takes them as they are.
    run(&mut ui, "cat");
    until(&mut ui, "cat", |app| text(app).starts_with("$ cat\n"));
    ime(&mut ui, Ime::Preedit("に".into(), None, vec![]));
    assert!(ui.tree().contains('に'));
    ui.snap("terminal-composing");
    ime(&mut ui, Ime::Commit("日本".into()));
    assert!(ui.app().features.terminal.composing.is_empty());
    key(&mut ui, Key::Enter, NONE);
    until(&mut ui, "the text", |app| {
        text(app).matches("日本\n").count() == 2
    });
}

#[test]
fn pasting_lines_asks_first_unless_the_program_can_tell() {
    let (mut ui, _, folder) = shell();
    paste(&mut ui, "echo $((20+22))");
    assert!(ui.app().confirm.is_none());
    key(&mut ui, Key::Enter, NONE);
    until(&mut ui, "one line", |app| shows(app, "42"));

    paste(&mut ui, "touch one\ntouch two\n");
    let ask = ui.app().confirm.as_ref().unwrap();
    assert_eq!(ask.title, "Paste 2 lines?");
    assert!(!ask.body.contains("touch"), "the clipboard stays private");
    ui.snap("terminal-paste");
    ui.press("button", "Cancel");
    paste(&mut ui, "touch three\ntouch four\n");
    ui.press("button", "Paste");
    let start = Instant::now();
    while !folder.join("four").exists() {
        assert!(start.elapsed() < Duration::from_secs(10));
        ui.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(folder.join("three").exists() && !folder.join("one").exists());

    // With bracketed paste the program knows it's a paste.
    focus(&mut ui);
    run(
        &mut ui,
        r"printf '\033[?2004h'; cat -v; printf '\033[?2004l'",
    );
    until(&mut ui, "bracketed paste", |app| {
        mode(app).contains(TermMode::BRACKETED_PASTE)
    });
    paste(&mut ui, "a\nb\x1b[201~c");
    assert!(ui.app().confirm.is_none());
    until(&mut ui, "the markers", |app| {
        let text = text(app);
        text.contains("^[[200~a") && text.contains("b[201~c^[[201~")
    });
}

#[test]
fn text_is_selected_with_the_pointer_and_copied_only_on_request() {
    let (mut ui, ..) = shell();
    expect(&mut ui, "echo alpha-$((1+1)) beta", "alpha-2 beta");
    let row = text(ui.app())
        .lines()
        .position(|l| l.trim_end() == "alpha-2 beta")
        .unwrap() as f32;
    let id = id(&mut ui);
    let name = format!("term-screen-{id}");
    let elements = ui.rt().elements();
    let area = elements.iter().find(|e| e.key.as_deref() == Some(&*name));
    let [left, top, ..] = area.unwrap().rect;
    let look = draw::Look::new(&rune_kit::Kit::neutral(true), 2.0);
    let at = |column: f32| (left + column * look.cell.0, top + (row + 0.5) * look.cell.1);
    let ((ax, ay), (bx, by)) = (at(0.1), at(7.1));
    ui.rt().pointer_down(ax, ay);
    ui.rt().pointer_move(bx, by);
    ui.rt().pointer_up(bx, by);
    ui.settle();
    assert!(copied(&mut ui).is_none(), "selecting alone copies nothing");
    ui.snap("terminal-selection");
    if drawn() {
        return;
    }
    key(&mut ui, Key::Command('c'), CMD);
    assert_eq!(copied(&mut ui).as_deref(), Some("alpha-2"));

    key(&mut ui, Key::Command('a'), CMD);
    key(&mut ui, Key::Command('c'), CMD);
    assert!(copied(&mut ui).unwrap().contains("alpha-2 beta"));
}

#[test]
fn scrollback_stays_put_until_someone_types() {
    let (mut ui, ..) = shell();
    run(
        &mut ui,
        "i=0; while [ $i -lt 200 ]; do i=$((i+1)); echo row $i; done",
    );
    until(&mut ui, "the rows", |app| text(app).contains("row 200"));
    let (x, y) = middle(&mut ui);
    let mut wheel = WheelEvent::default();
    (wheel.x, wheel.y, wheel.dy, wheel.precise) = (x, y, 800.0, true);
    ui.rt().wheel_event(wheel);
    ui.settle();
    let offset = |app: &App| app.features.terminal.current().unwrap().1.screen.offset();
    assert!(offset(ui.app()) > 10);
    audit(&mut ui);
    ui.snap("terminal-scrolled");
    ui.press("button", "Go to latest output");
    assert_eq!(offset(ui.app()), 0);
    let shift = Mods {
        shift: true,
        ..NONE
    };
    key(&mut ui, Key::PageUp, shift);
    assert!(offset(ui.app()) > 0);
    write(&mut ui, "x");
    assert_eq!(offset(ui.app()), 0);
}

// Unknown outcomes

/// A shell whose replies can be lost on the way back.
fn lossy() -> (Ui, PathBuf, LossyProxy, tokio::runtime::Runtime) {
    let (ui, proxy, net) = through(Server::start());
    let (ui, _, folder) = shell_in(ui);
    (ui, folder, proxy, net)
}

fn through(server: Server) -> (Ui, LossyProxy, tokio::runtime::Runtime) {
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let ui = Ui::with(server, move |server| {
        Box::pin(async move {
            let api: Arc<Api> = connect_direct(&url, token, None, Some(server.dir.path())).await?;
            Ok(api)
        })
    });
    (ui, proxy, net)
}

fn held(app: &App) -> bool {
    app.features.terminal.current().unwrap().1.held.is_some()
}

#[test]
fn unconfirmed_input_pauses_typing_and_never_runs_twice() {
    let (mut ui, folder, proxy, _net) = lossy();
    let log = folder.join("log");
    let lines = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .count()
    };
    write(&mut ui, "echo ran >> log");
    until(&mut ui, "the command", |app| {
        text(app).contains("echo ran >> log")
    });
    proxy.lose_replies(true);
    key(&mut ui, Key::Enter, NONE);
    until(&mut ui, "the lost reply", held);
    assert!(
        ui.app().unresolved.is_empty(),
        "keystrokes stay out of recovery"
    );
    // It did run. Whatever is typed now must not.
    write(&mut ui, "echo more >> log");
    key(&mut ui, Key::Enter, NONE);
    proxy.lose_replies(false);
    until(&mut ui, "the connection", |app| {
        app.features.terminal.current().unwrap().1.failure.is_none()
    });
    let tree = ui.tree();
    assert!(tree.contains("Typing is paused"), "{tree}");
    assert!(!tree.contains("Send terminal input"));
    audit(&mut ui);
    ui.snap("terminal-unconfirmed");
    until(&mut ui, "the first run", |_| lines() == 1);

    ui.press("button", "Retry same input");
    until(&mut ui, "the receipt", |app| {
        let (_, session) = app.features.terminal.current().unwrap();
        session.held.is_none() && !session.busy()
    });
    focus(&mut ui);
    expect(&mut ui, "echo $((40+2))", "42");
    assert_eq!(lines(), 1, "the same request ran twice");

    // Or let it go and carry on.
    proxy.lose_replies(true);
    write(&mut ui, "#");
    until(&mut ui, "another lost reply", held);
    proxy.lose_replies(false);
    ui.press("button", "Continue without it");
    assert!(!held(ui.app()));
    focus(&mut ui);
    key(&mut ui, Key::Text("c".into()), CTRL);
    expect(&mut ui, "echo $((50+5))", "55");
    assert_eq!(lines(), 1);
}

#[test]
fn an_unconfirmed_resize_is_settled_by_reading() {
    let (mut ui, _, proxy, _net) = lossy();
    let before = ui.app().features.terminal.size.unwrap();
    proxy.lose_replies(true);
    ui.act(|app| app.inspector = PaneState::new(800.0).range(320.0, 900.0));
    let start = Instant::now();
    let tried = |ui: &mut Ui| {
        let api = ui.app().api.clone().unwrap();
        api.log()
            .iter()
            .any(|call| call.method == "terminal.resize" && call.failure.is_some())
    };
    while !tried(&mut ui) {
        assert!(start.elapsed() < Duration::from_secs(10));
        ui.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    ui.settle();
    assert!(ui.app().unresolved.is_empty());
    proxy.lose_replies(false);
    until(&mut ui, "the real size", |app| {
        app.features.terminal.size.unwrap().columns > before.columns && fits(app)
    });
    let size = ui.app().features.terminal.size.unwrap();
    expect(
        &mut ui,
        "stty size",
        &format!("{} {}", size.rows, size.columns),
    );
}

#[test]
fn unconfirmed_opens_and_closes_are_settled_by_the_list() {
    let server = Server::start();
    let (mut ui, proxy, _net) = through(server);
    let project = ui.project("app");
    beside(&mut ui, Some(&project));
    ui.press("button", "Open terminal");
    prompt(&mut ui);
    proxy.lose_replies(true);
    ui.press("button", "New terminal");
    until(&mut ui, "the lost reply", |app| {
        app.features.terminal.opening.is_empty()
    });
    proxy.lose_replies(false);
    assert_eq!(ui.app().unresolved.len(), 1, "opening stays in recovery");
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    ui.until_shown("tab", "Terminal 2");
    assert_eq!(terminals(&ui).len(), 2);

    ui.press("button", "Close Terminal 2");
    proxy.lose_replies(true);
    ui.press("button", "Close terminal");
    until(&mut ui, "the lost reply", |app| {
        app.features.terminal.closing.is_empty()
    });
    proxy.lose_replies(false);
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    until(&mut ui, "the end of that shell", |app| {
        app.features.terminal.shells.len() == 1
    });
    assert_eq!(terminals(&ui).len(), 1);
}

// Fitting in

#[test]
fn everything_fits_the_smallest_window() {
    let mut ui = Ui::start();
    ui.rt().set_viewport((760.0, 480.0), 2.0);
    let project = ui.project("app");
    beside(&mut ui, Some(&project));
    ui.act(|app| {
        app.inspector =
            PaneState::new(crate::shell::PANEL_MIN).range(crate::shell::PANEL_MIN, 900.0)
    });
    ui.until_shown("button", "Open terminal");
    audit(&mut ui);
    ui.snap("terminal-consent-small");
    ui.press("button", "Open terminal");
    until(&mut ui, "the prompt", |app| {
        text(app).starts_with("$") && fits(app)
    });
    audit(&mut ui);
    ui.snap("terminal-small");
}

#[test]
fn programs_get_the_mouse_unless_shift_is_held() {
    let (mut ui, ..) = shell();
    run(&mut ui, r"printf '\033[?1000h\033[?1006h'; cat -v");
    until(&mut ui, "mouse reports", |app| {
        mode(app).intersects(TermMode::MOUSE_MODE)
    });
    let (x, y) = middle(&mut ui);
    ui.rt().pointer_down(x, y);
    ui.rt().pointer_up(x, y);
    key(&mut ui, Key::Enter, NONE);
    until(&mut ui, "a press and a release", |app| {
        let text = text(app);
        text.contains("^[[<0;") && text.contains('m')
    });
    let mut wheel = WheelEvent::default();
    (wheel.x, wheel.y, wheel.dy, wheel.precise) = (x, y, 40.0, true);
    // Held, Shift gives the wheel back to the scrollback.
    wheel.mods.shift = true;
    ui.rt().wheel_event(wheel);
    ui.settle();
    wheel.mods.shift = false;
    wheel.dy = -40.0;
    ui.rt().wheel_event(wheel);
    key(&mut ui, Key::Enter, NONE);
    until(&mut ui, "the wheel", |app| text(app).contains("^[[<65;"));
    assert!(!text(ui.app()).contains("^[[<64;"));
}

#[test]
fn the_panel_works_at_its_narrowest() {
    let mut ui = Ui::start();
    let project = ui.project("a-project-with-quite-a-long-name-for-a-narrow-panel");
    beside(&mut ui, Some(&project));
    ui.act(|app| {
        app.inspector =
            PaneState::new(crate::shell::PANEL_MIN).range(crate::shell::PANEL_MIN, 900.0)
    });
    ui.until_shown("button", "Open terminal");
    audit(&mut ui);
    ui.snap("terminal-consent-narrow");
    ui.rt().window_focus(true);
    ui.press("button", "Open terminal");
    until(&mut ui, "the prompt", |app| text(app).starts_with("$"));
    for count in 2..=4 {
        ui.press("button", "New terminal");
        until(&mut ui, "another", |app| {
            app.features.terminal.shells.len() == count && text(app).starts_with("$")
        });
    }
    expect(&mut ui, "echo $((40+2))", "42");
    audit(&mut ui);
    ui.snap("terminal-narrow");
    // The new tab was brought into view.
    let elements = ui.rt().elements();
    let last = elements.iter().rfind(|e| e.role == "tab").unwrap().rect;
    assert!(last[0] >= 920.0 && last[0] + last[2] <= 1240.0, "{last:?}");
}

// Pieces

fn code(key: Key, mods: Mods, mode: TermMode) -> String {
    let event = KeyEvent { key, mods };
    let bytes = keys::encode(&event, Some('b'), mode, false).unwrap_or_default();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn keys_match_xterm() {
    let plain = TermMode::empty();
    let shift = Mods {
        shift: true,
        ..NONE
    };
    let alt = Mods { alt: true, ..NONE };
    for (key, mods, mode, expected) in [
        (Key::Up, NONE, plain, "\x1b[A"),
        (Key::Up, NONE, TermMode::APP_CURSOR, "\x1bOA"),
        (Key::Up, CTRL, TermMode::APP_CURSOR, "\x1b[1;5A"),
        (Key::Left, alt, plain, "\x1bb"),
        (Key::Home, NONE, plain, "\x1b[H"),
        (Key::Delete, NONE, plain, "\x1b[3~"),
        (Key::PageUp, CTRL, plain, "\x1b[5;5~"),
        (Key::Tab, shift, plain, "\x1b[Z"),
        (Key::Backspace, NONE, plain, "\x7f"),
        (Key::Backspace, alt, plain, "\x1b\x7f"),
        (Key::Function(1), NONE, plain, "\x1bOP"),
        (Key::Function(4), shift, plain, "\x1b[1;2S"),
        (Key::Function(5), NONE, plain, "\x1b[15~"),
        (Key::Function(12), NONE, plain, "\x1b[24~"),
        (Key::Function(200), NONE, plain, ""),
        (Key::Text("c".into()), CTRL, plain, "\x03"),
        (Key::Text(" ".into()), CTRL, plain, "\0"),
        (Key::Text("[".into()), CTRL, plain, "\x1b"),
        (Key::Text("é".into()), NONE, plain, "é"),
        (Key::Text("∫".into()), alt, plain, "∫"),
    ] {
        assert_eq!(code(key.clone(), mods, mode), expected, "{key:?}");
    }
    let event = KeyEvent {
        key: Key::Text("∫".into()),
        mods: alt,
    };
    let meta = keys::encode(&event, Some('b'), plain, true);
    assert_eq!(meta.as_deref(), Some(&b"\x1bb"[..]));
}

#[test]
fn the_mouse_is_reported_in_both_forms() {
    use alacritty_terminal::index::{Column, Line, Point};
    let at = Point::new(Line(4), Column(9));
    let sgr = TermMode::SGR_MOUSE;
    let report = |press, mode| keys::mouse(0, press, at, NONE, mode).unwrap();
    assert_eq!(report(keys::Press::Down, sgr), b"\x1b[<0;10;5M");
    assert_eq!(report(keys::Press::Drag, sgr), b"\x1b[<32;10;5M");
    assert_eq!(report(keys::Press::Up, sgr), b"\x1b[<0;10;5m");
    let old = report(keys::Press::Down, TermMode::empty());
    assert_eq!(old, [0x1b, b'[', b'M', 32, 42, 37]);
    let far = Point::new(Line(4), Column(400));
    assert!(keys::mouse(0, keys::Press::Down, far, NONE, TermMode::empty()).is_none());
}

#[test]
fn every_box_character_is_drawn_or_left_to_the_font() {
    let cell = lines::Cell {
        x: 0.0,
        w: 7.0,
        h: 16.0,
        px: 0.5,
        color: Color::WHITE,
    };
    let drawn = |letter: char| {
        let mut shape = Shape::new();
        lines::draw(&mut shape, letter, &cell).map(|()| shape.is_empty())
    };
    for code in 0x2500..=0x259f {
        let letter = char::from_u32(code).unwrap();
        let dashed = matches!(code, 0x2504..=0x250b | 0x254c..=0x254f);
        let expected = if dashed { None } else { Some(false) };
        assert_eq!(drawn(letter), expected, "{letter} U+{code:X}");
    }
    assert_eq!(drawn('a'), None);
}

#[test]
fn an_escape_cut_by_lost_output_does_not_swallow_the_next_text() {
    let mut screen = Screen::new(Size {
        columns: 20,
        rows: 3,
    });
    screen.feed(b"\x1b[31mred\x1b]0;half a title", false);
    screen.skip();
    screen.feed(b"plain", false);
    assert!(screen.text().starts_with("redplain"), "{}", screen.text());
}

#[test]
fn styles_and_boxes_look_right() {
    let (mut ui, _, folder) = shell();
    let show = r#"printf '\033[2J\033[H'
for i in 0 1 2 3 4 5 6 7; do printf "\033[3${i}mcolor$i \033[0m"; done; echo
for i in 0 1 2 3 4 5 6 7; do printf "\033[9${i}mcolor$i \033[0m"; done; echo
for i in 0 1 2 3 4 5 6 7; do printf "\033[4${i}m bg $i  \033[0m"; done; echo
i=16; while [ $i -lt 76 ]; do printf "\033[48;5;${i}m \033[0m"; i=$((i+1)); done; echo
printf '\033[1mbold\033[0m \033[2mfaint\033[0m \033[3mitalic\033[0m \033[4msingle\033[0m \033[4:2mdouble\033[0m \033[4:3mcurly\033[0m \033[9mstrike\033[0m \033[7minverse\033[0m\n'
printf '┌──┬──┐ ╔══╦══╗ ┏━━┳━━┓ ╭──╮ ╒══╕ ╓──╖\n│  │  │ ║  ║  ║ ┃  ┃  ┃ │  │ │  │ ║  ║\n├──┼──┤ ╠══╬══╣ ┣━━╋━━┫ ╰──╯ ╞══╡ ╟──╢\n└──┴──┘ ╚══╩══╝ ┗━━┻━━┛ ╱╲╳  ╘══╛ ╙──╜\n'
printf '▁▂▃▄▅▆▇█ ▏▎▍▌▋▊▉ ░▒▓ ▖▗▘▝▞▚\n宽字符 mixed 한글 🙂 ok | aligned\n1234567 mixed 1234 12 ok | aligned\n'
"#;
    std::fs::write(folder.join("show.sh"), show).unwrap();
    run(&mut ui, "/bin/sh show.sh");
    until(&mut ui, "the sheet", |app| {
        text(app).contains("ok | aligned\n$")
    });
    ui.snap("terminal-styles");
    audit(&mut ui);
}

/// A managed server with a trusted project per name, and another window of it.
struct Pair {
    ui: Ui,
    managed: Arc<Managed>,
    other: Arc<Api>,
    projects: Vec<(String, String)>,
}

impl Pair {
    fn new(names: &[&str]) -> Self {
        let managed = Arc::new(Managed::new());
        let service = managed.clone();
        let mut ui = Ui::with(Server::start(), move |_| {
            Box::pin(async move { service.connect().await })
        });
        let other = ui.tokio.block_on(managed.connect()).unwrap();
        let mut projects = vec![];
        for name in names {
            let path = ui.server.repository(name).to_str().unwrap().to_owned();
            let input = Register {
                request_id: fresh_id(),
                path: path.clone(),
                name: Some((*name).into()),
                trusted: true,
            };
            let item = other.prepare(PROJECT_REGISTER, &input, None, "").unwrap();
            let made = ui.tokio.block_on(other.send(&item)).unwrap();
            projects.push((made["projectId"].as_str().unwrap().to_owned(), path));
        }
        ui.until("the projects", |app| {
            app.shared.projects.len() == names.len()
        });
        ui.act(|app| {
            app.inspector = PaneState::new(600.0).range(320.0, 900.0);
            app.pane = Pane::Terminal;
            app.go(crate::Route::New);
        });
        Self {
            ui,
            managed,
            other,
            projects,
        }
    }

    fn choose(&mut self, name: &str) {
        self.ui.press("combobox", "Project");
        self.ui.press("option", name);
    }

    /// Trust goes away and comes back, changed in the other window.
    fn retrust(&self, at: usize) {
        for trusted in [false, true] {
            let (project_id, path) = self.projects[at].clone();
            let input = Bind {
                request_id: fresh_id(),
                project_id,
                path,
                trusted,
            };
            let item = self.other.prepare(PROJECT_BIND, &input, None, "").unwrap();
            self.ui.tokio.block_on(self.other.send(&item)).unwrap();
        }
    }

    /// The server won't stop while a shell is open.
    fn end(mut self) {
        focus(&mut self.ui);
        run(&mut self.ui, "exit");
        until(&mut self.ui, "the end", |app| {
            let shells = &app.features.terminal.shells;
            shells.iter().all(|shell| !shell.running)
        });
        let api = self.ui.app().api.clone().unwrap();
        let endpoint = api.endpoint().unwrap().clone();
        self.ui.act(App::disconnect);
        // The server notices the end of the shell a moment later.
        let start = std::time::Instant::now();
        loop {
            let stopped = self.managed.profile.stop(&endpoint);
            match self.ui.tokio.block_on(stopped) {
                Ok(_) => return,
                Err(_) if start.elapsed().as_secs() < 5 => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(failure) => panic!("{failure}"),
            }
        }
    }
}

fn prompt(ui: &mut Ui) {
    until(ui, "the prompt", |app| text(app).starts_with("$"));
}

#[test]
fn a_changed_project_keeps_its_terminals_closed_until_the_person_continues() {
    let mut pair = Pair::new(&["app"]);
    pair.choose("app");
    pair.ui.until_shown("button", "Open terminal");
    assert_eq!(attempts(&mut pair.ui, "terminal.list"), 0);
    pair.ui.press("button", "Open terminal");
    prompt(&mut pair.ui);
    let before = attempts(&mut pair.ui, "terminal.open");

    pair.retrust(0);
    // The app may see trust gone for a moment, which asks again at once.
    pair.ui.until("the end of access", |app| {
        let state = &app.features.terminal;
        super::ended(state) || state.consent.is_empty()
    });
    pair.ui.snap("terminal-access-ended");
    if pair.ui.shows("button", "Continue") {
        pair.ui.space("button", "Continue");
        pair.ui.pause();
        let at = pair.ui.until_any_focus();
        assert!(
            at.ends_with("terminal") || at.ends_with("terminals"),
            "{at}"
        );
    }
    assert_eq!(attempts(&mut pair.ui, "terminal.open"), before);
    // What shells may do is asked again, and then a new one works.
    pair.ui.settle();
    let card = ["Show terminals", "Open terminal"]
        .into_iter()
        .find(|name| pair.ui.shows("button", name));
    pair.ui.press("button", card.expect("the question"));
    pair.ui.until("a shell", |app| {
        let state = &app.features.terminal;
        state.opening.is_empty() && !state.shells.is_empty()
    });
    prompt(&mut pair.ui);
    pair.end();
}

#[test]
fn an_empty_panel_has_a_way_on_after_access_ends() {
    let mut pair = Pair::new(&["app"]);
    pair.choose("app");
    pair.ui.press("button", "Open terminal");
    prompt(&mut pair.ui);
    pair.ui.press("button", "Close Terminal 1");
    pair.ui.press("button", "Close terminal");
    pair.ui.until_shown("button", "New terminal");
    pair.ui.hold();
    pair.retrust(0);
    pair.ui.press("button", "New terminal");
    pair.ui.until_shown("button", "Open terminal");
    assert!(pair.ui.tree().contains("access to terminals here ended"));
    audit(&mut pair.ui);
    pair.ui.snap("terminal-access-ended-empty");
    pair.ui.press("button", "Open terminal");
    prompt(&mut pair.ui);
    pair.end();
}

#[test]
fn a_late_refusal_stays_with_the_project_it_was_for() {
    let mut pair = Pair::new(&["one", "two"]);
    pair.choose("one");
    pair.ui.press("button", "Open terminal");
    prompt(&mut pair.ui);
    pair.ui.press("button", "Close Terminal 1");
    pair.ui.press("button", "Close terminal");
    pair.ui.until_shown("button", "New terminal");
    pair.choose("two");
    pair.ui.press("button", "Open terminal");
    prompt(&mut pair.ui);
    pair.choose("one");
    pair.ui.until_shown("button", "New terminal");
    pair.ui.hold();
    pair.retrust(0);
    // Open one's shell, then look at two before the answer arrives.
    let two = pair.projects[1].0.clone();
    pair.ui.rt().update(|app, _| {
        super::open(app);
        assert!(!app.features.terminal.opening.is_empty());
        app.features.composer.drafts.new.start.project = Some(two);
        super::opened(app);
    });
    pair.ui.until("the answer", |app| {
        app.features.terminal.opening.is_empty() && app.features.terminal.loaded
    });
    assert!(pair.ui.app().features.terminal.refused.is_none());
    assert!(!pair.ui.shows("button", "Continue"));
    assert!(pair.ui.tree().contains("Open a terminal in one: "));
    prompt(&mut pair.ui);
    pair.end();
}

#[test]
fn saving_the_same_folder_keeps_its_shells() {
    let mut pair = Pair::new(&["app"]);
    pair.choose("app");
    pair.ui.press("button", "Open terminal");
    prompt(&mut pair.ui);
    let shell = id(&mut pair.ui);
    let settings = crate::Route::Settings(crate::Section::Projects);
    pair.ui.act(|app| app.go(settings));
    pair.ui.press("button", "Change folder app");
    let path = pair.projects[0].1.clone();
    pair.ui.fill("Folder path", &path);
    pair.ui.press("radio", "Trust this folder");
    pair.ui.press("button", "Use this folder");
    pair.ui.until_shown("button", "Change folder app");
    pair.ui.act(|app| app.go(crate::Route::New));
    prompt(&mut pair.ui);
    assert_eq!(id(&mut pair.ui), shell);
    assert!(!pair.ui.tree().contains("was closed elsewhere"));
    pair.end();
}

#[test]
fn a_retry_that_never_arrives_keeps_the_question() {
    let (mut ui, folder, proxy, net) = lossy();
    let log = folder.join("log");
    let lines = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .count()
    };
    write(&mut ui, "echo ran >> log");
    until(&mut ui, "the command", |app| {
        text(app).contains("echo ran >> log")
    });
    proxy.lose_replies(true);
    key(&mut ui, Key::Enter, NONE);
    until(&mut ui, "the lost reply", held);
    // The server took the input. The shell runs it a moment later.
    until(&mut ui, "the first run", |_| lines() == 1);
    // The way to the server is gone for a moment, as when a tunnel drops.
    let port = proxy.url.trim_start_matches("http://").to_owned();
    net.shutdown_background();
    std::thread::sleep(Duration::from_millis(300));
    ui.press("button", "Retry same input");
    until(&mut ui, "an answer", |app| {
        !app.features.terminal.current().unwrap().1.busy()
    });
    let kept = held(ui.app());
    // The way comes back.
    let target = ui.server.url.trim_start_matches("http://").to_owned();
    let net = tokio::runtime::Runtime::new().unwrap();
    net.spawn(async move {
        let listener = tokio::net::TcpListener::bind(port).await.unwrap();
        while let Ok((mut inbound, _)) = listener.accept().await {
            let mut outbound = tokio::net::TcpStream::connect(&target).await.unwrap();
            tokio::spawn(async move {
                tokio::io::copy_bidirectional(&mut inbound, &mut outbound)
                    .await
                    .ok();
            });
        }
    });
    until(&mut ui, "the connection", |app| {
        app.features.terminal.current().unwrap().1.failure.is_none()
    });
    if !kept {
        focus(&mut ui);
        write(&mut ui, "echo ran >> log");
        key(&mut ui, Key::Enter, NONE);
        std::thread::sleep(Duration::from_millis(1500));
        ui.settle();
    }
    assert!(kept, "the app forgot that the first input may have run");
}

#[test]
fn a_full_server_says_where_the_terminals_are() {
    let mut ui = Ui::start();
    let other = ui.project("other");
    let project = ui.project("sample");
    for _ in 0..16 {
        ui.call(
            "terminal.open",
            serde_json::json!({"requestId": lil_rune_core::fresh_id(), "projectId": other, "columns": 80, "rows": 24}),
        );
    }
    let thread = ui.call("thread.start", serde_json::json!({"requestId": "t", "projectId": project, "agent": "fake", "access": "none", "prompt": "hello"}));
    let id = thread["threadId"].as_str().unwrap().to_owned();
    ui.until("lists", |app| {
        app.shared.threads.len() == 1 && app.shared.projects.len() == 2
    });
    ui.act(move |app| {
        app.open_thread(id);
        app.show_pane(crate::Pane::Terminal);
    });
    ui.until_shown("button", "Open terminal");
    ui.press("button", "Open terminal");
    ui.until("the refusal", |app| app.features.terminal.refused.is_some());
    ui.settle();
    assert!(ui.tree().contains("counting every project"));
}

#[test]
fn settling_a_terminal_notice_goes_back_to_the_terminal() {
    let (mut ui, _folder, proxy, _net) = lossy();
    for press in ["Continue without it", "Retry same input", "Hide this note"] {
        if press == "Hide this note" {
            ui.act(|app| {
                let id = app.features.terminal.current().unwrap().0.to_owned();
                let session = app.features.terminal.sessions.get_mut(&id).unwrap();
                session.gap = Some(Gap::Skipped);
            });
        } else {
            focus(&mut ui);
            proxy.lose_replies(true);
            write(&mut ui, "#");
            until(&mut ui, "the loss", held);
            proxy.lose_replies(false);
            until(&mut ui, "the connection", |app| {
                app.features.terminal.current().unwrap().1.failure.is_none()
            });
        }
        ui.space("button", press);
        until(&mut ui, "the grid", |app| app.features.terminal.focused);
    }
}

fn message(ui: &mut Ui) -> String {
    let id = ui.app().thread_id().unwrap().to_owned();
    crate::features::composer::words(ui.app(), &id)
}

fn go_on_writing(ui: &mut Ui) {
    ui.rt().focus_by_role("textbox", "Message");
    ui.settle();
    write(ui, "Explain ");
}

/// The rest of a message never becomes a command.
#[track_caller]
fn still_writing(ui: &mut Ui) {
    // A shell always has a request open, so there's no quiet to wait for.
    for _ in 0..30 {
        ui.settle();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(ui.focused(), "Message");
    write(ui, "echo $((40+2))");
    assert_eq!(message(ui), "Explain echo $((40+2))");
}

#[test]
fn a_slow_shell_leaves_the_keyboard_alone() {
    use crate::recovery::{Act, tapped};
    let (ui, tap) = tapped(Server::start());
    let (mut ui, ..) = shell_in(ui);
    tap.set("terminal.open", Act::HoldReply);
    ui.press("button", "New terminal");
    go_on_writing(&mut ui);
    tap.pass();
    until(&mut ui, "a second shell", |app| {
        app.features.terminal.shells.len() == 2 && text(app).starts_with("$")
    });
    still_writing(&mut ui);
}

#[test]
fn a_slow_close_leaves_the_keyboard_alone() {
    use crate::recovery::{Act, tapped};
    let (ui, tap) = tapped(Server::start());
    let (mut ui, ..) = shell_in(ui);
    ui.press("button", "New terminal");
    until(&mut ui, "a second shell", |app| {
        app.features.terminal.shells.len() == 2 && text(app).starts_with("$")
    });
    tap.set("terminal.close", Act::HoldReply);
    ui.press("button", "Close Terminal 2");
    ui.press("button", "Close terminal");
    go_on_writing(&mut ui);
    tap.pass();
    until(&mut ui, "the close", |app| {
        app.features.terminal.shells.len() == 1 && text(app).starts_with("$")
    });
    still_writing(&mut ui);
}

/// Pressing the open tab goes to its screen at once, and is over then.
#[test]
fn an_old_press_on_a_tab_is_forgotten() {
    let (mut ui, ..) = shell();
    ui.press("button", "New terminal");
    until(&mut ui, "a second shell", |app| {
        app.features.terminal.shells.len() == 2 && text(app).starts_with("$")
    });
    let second = id(&mut ui);
    ui.press("tab", "Terminal 2");
    ui.until_focused("Terminal 2");
    assert!(ui.app().features.terminal.focused);
    go_on_writing(&mut ui);
    ui.call(
        "terminal.close",
        json!({"requestId": fresh_id(), "terminalId": second}),
    );
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    until(&mut ui, "the other", |app| {
        app.features.terminal.shells.len() == 1 && text(app).starts_with("$")
    });
    still_writing(&mut ui);
}

/// The side panel used to go away while its conversation was read again, and
/// the message box took the focus and what was typed next.
#[test]
fn a_restart_never_sends_a_command_to_the_agent() {
    let (mut ui, ..) = shell();
    ui.until_shown("textbox", "Message");
    focus(&mut ui);
    write(&mut ui, "rm -r ");
    ui.come_back();
    ui.until("live", |app| app.live);
    ui.until_shown("textbox", "Message");
    write(&mut ui, "build");
    assert_eq!(message(&mut ui), "");
    key(&mut ui, Key::Enter, NONE);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        ui.settle();
    }
    assert!(!ui.sent("turn.start"));
}

/// A server that moved brings its follow along, and can move again before
/// anything is pressed.
#[test]
fn a_second_restart_never_sends_a_command_to_the_agent() {
    let (mut ui, ..) = shell();
    ui.until_shown("textbox", "Message");
    focus(&mut ui);
    for words in ["rm -r ", "build"] {
        write(&mut ui, words);
        ui.moved();
        ui.until("live", |app| app.live);
        ui.until_shown("textbox", "Message");
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            ui.settle();
        }
    }
    write(&mut ui, "now");
    assert_eq!(message(&mut ui), "");
}

/// The same when the project goes away beside a new conversation.
#[test]
fn a_removed_project_never_moves_typing_into_the_message() {
    let (mut ui, ..) = shell();
    ui.until_shown("textbox", "Message");
    ui.act(|app| app.go(crate::Route::New));
    ui.until_shown("combobox", "Project");
    if !ui.app().paneled() {
        ui.press("combobox", "Project");
        ui.press("option", "app");
    }
    ui.act(|app| app.show_pane(crate::Pane::Files));
    ui.until_shown("textbox", "Search in files");
    ui.rt().focus_by_role("textbox", "Search in files");
    ui.settle();
    ui.type_out("rm ");
    // A list on its way would bring the project back.
    ui.hold();
    let link = ui.app().link.clone();
    link.post(|app| app.shared.projects.clear());
    for _ in 0..20 {
        ui.settle();
    }
    assert!(!ui.app().paneled());
    assert_eq!(ui.focused(), "");
}

/// What's typed after closing a notice goes on to the shell, not to an agent.
#[test]
fn closing_a_notice_goes_back_to_the_shell() {
    let (mut ui, ..) = shell();
    let screen = format!("term-screen-{}", id(&mut ui));
    for by_mouse in [true, false] {
        let key = screen.clone();
        ui.rt().update(move |_, tx| tx.focus(key, false));
        ui.settle();
        let shell = ui.focused();
        ui.act(|app| app.notices.clear());
        ui.act(|app| app.notify("Something finished"));
        if by_mouse {
            ui.click("button", "Close notice");
        } else {
            ui.space("button", "Close notice");
        }
        for _ in 0..20 {
            ui.settle();
        }
        assert!(ui.app().notices.is_empty());
        assert_eq!(ui.focused(), shell, "by mouse: {by_mouse}");
        expect(&mut ui, "echo $((40 + 2))", "42");
        run(&mut ui, "clear");
        until(&mut ui, "a clear screen", |app| !shows(app, "42"));
    }
    assert_eq!(message(&mut ui), "");
}

#[test]
fn settling_an_action_goes_back_to_the_shell() {
    for by_mouse in [true, false] {
        let (mut ui, proxy, _net) = through(Server::start());
        ui = shell_in(ui).0;
        proxy.lose_replies(true);
        ui.act(|app| {
            let input: lil_rune_core::protocol::CreateSection =
                serde_json::from_value(json!({"requestId": fresh_id(), "name": "Later"})).unwrap();
            let method = lil_rune_core::protocol::methods::SECTION_CREATE;
            app.send(method, input, None, "Create section", |_, _| {});
        });
        ui.until("the loss", |app| app.unresolved.len() == 1);
        proxy.lose_replies(false);
        ui.until("the stream", |app| app.live);
        ui.until_shown("button", "I checked it");
        let key = format!("term-screen-{}", id(&mut ui));
        ui.rt().update(move |_, tx| tx.focus(key, false));
        ui.settle();
        let shell = ui.focused();
        if by_mouse {
            ui.click("button", "I checked it");
        } else {
            ui.space("button", "I checked it");
        }
        ui.until("the end of it", |app| app.unresolved.is_empty());
        for _ in 0..20 {
            ui.settle();
        }
        assert_eq!(ui.focused(), shell, "by mouse: {by_mouse}");
        write(&mut ui, "rm");
        assert_eq!(message(&mut ui), "");
    }
}

#[test]
fn a_shell_that_cant_be_resized_shows_its_newest_lines() {
    let (mut ui, ..) = shell();
    ui.resize(1240.0, 900.0);
    until(&mut ui, "the fit", fits);
    expect(&mut ui, "seq 1 80", "80");
    ui.server.stop();
    ui.until("the drop", |app| !app.live && app.stream_failure.is_some());
    ui.resize(1240.0, 560.0);
    ui.pause();
    assert!(!fits(ui.app()), "the server is gone");
    let all = ui.rt().elements();
    let find = |key: &str| {
        let found = all.iter().find(|e| e.key.as_deref() == Some(key));
        found.unwrap().rect
    };
    let area = find("term-area");
    let screen = find(&format!("term-screen-{}", id(&mut ui)));
    let (end, bottom) = (screen[1] + screen[3], area[1] + area[3]);
    assert!(screen[1] < area[1], "the oldest rows are cut");
    assert!(end <= bottom + 1.0, "the newest end at {end}, not {bottom}");
    ui.snap("terminal-off-newest");
}

#[test]
fn closing_the_last_shell_leads_to_a_new_one() {
    let (mut ui, ..) = shell();
    ui.space("button", "Terminal actions");
    ui.pause();
    while !ui.focused().starts_with("Close") {
        ui.key(Key::Down);
    }
    ui.key(Key::Enter);
    ui.until_shown("button", "Close terminal");
    ui.leads("Close terminal", "New terminal");
}

/// The rows in sight, from the top.
fn in_sight(app: &App) -> Vec<String> {
    use alacritty_terminal::{
        grid::Dimensions,
        index::{Column, Line, Point},
    };
    let state = &app.features.terminal;
    let screen = &state.current().unwrap().1.screen;
    let (rows, fits) = (screen.size().rows, state.size.unwrap().rows);
    let above = screen.above(state.size);
    let row = |row: u16| {
        let line = Line(i32::from(row) - screen.offset() as i32);
        let end = Column(screen.term.columns() - 1);
        let text = screen
            .term
            .bounds_to_string(Point::new(line, Column(0)), Point::new(line, end));
        text.trim_end().to_owned()
    };
    (above..rows.min(above + fits)).map(row).collect()
}

#[test]
fn text_stays_in_sight_in_a_shorter_panel_without_a_caret() {
    let (mut ui, ..) = shell();
    ui.resize(1240.0, 900.0);
    until(&mut ui, "the fit", fits);
    run(&mut ui, "echo result-of-the-work; exit 3");
    until(&mut ui, "the end", |app| {
        let (_, session) = app.features.terminal.current().unwrap();
        !session.shell.running && !session.screen.mode().contains(TermMode::SHOW_CURSOR)
    });
    for (width, height) in [(1240.0, 700.0), (1240.0, 480.0), (760.0, 480.0)] {
        ui.resize(width, height);
        ui.pause();
        let rows = in_sight(ui.app());
        assert!(
            rows.iter().any(|row| row == "result-of-the-work"),
            "{rows:?}"
        );
    }
    ui.snap("terminal-ended-short");
}

#[test]
fn a_shorter_panel_scrolls_through_every_line() {
    let (mut ui, ..) = shell();
    ui.resize(1240.0, 900.0);
    until(&mut ui, "the fit", fits);
    expect(&mut ui, "seq 1 200", "200");
    ui.server.stop();
    ui.until("the drop", |app| !app.live && app.stream_failure.is_some());
    // Its notice would change how long a page is.
    ui.until("the shell's own trouble", |app| {
        let (_, session) = app.features.terminal.current().unwrap();
        session.failure.is_some()
    });
    ui.resize(1240.0, 560.0);
    ui.pause();
    let screen = format!("term-screen-{}", id(&mut ui));
    ui.rt().update(move |_, tx| tx.focus(screen, false));
    ui.settle();
    let numbers = |ui: &mut Ui| -> Vec<u32> {
        let rows = in_sight(ui.app());
        rows.iter().filter_map(|row| row.parse().ok()).collect()
    };
    let shift = Mods {
        shift: true,
        ..NONE
    };
    let newest = numbers(&mut ui);
    let height = ui.app().features.terminal.size.unwrap().rows;
    assert_eq!(newest.last(), Some(&200));
    for step in [Key::PageUp, Key::PageDown] {
        let mut seen = std::collections::BTreeSet::from_iter(numbers(&mut ui));
        for _ in 0..16 {
            key(&mut ui, step.clone(), shift);
            seen.extend(numbers(&mut ui));
            ui.pause();
            let now = ui.app().features.terminal.size.unwrap().rows;
            assert_eq!(now, height, "the panel's height changed");
            let all = ui.rt().elements();
            let find = |key: &str| all.iter().find(|e| e.key.as_deref() == Some(key));
            let area = find("term-area").unwrap().rect;
            if let Some(thumb) = find("term-thumb").map(|thumb| thumb.rect) {
                assert!(thumb[1] >= area[1] - 0.5, "{thumb:?} {area:?}");
                assert!(
                    thumb[1] + thumb[3] <= area[1] + area[3] + 0.5,
                    "{thumb:?} {area:?}"
                );
            }
        }
        assert_eq!(seen, (1..=200).collect(), "{step:?}");
    }
    assert_eq!(numbers(&mut ui), newest);
    key(&mut ui, Key::Home, shift);
    assert_eq!(numbers(&mut ui).first(), Some(&1));
    key(&mut ui, Key::End, shift);
    assert_eq!(numbers(&mut ui), newest);
}

#[test]
fn an_ended_terminals_long_lines_wrap_in_a_narrower_panel() {
    let wide = |ui: &mut Ui, width: f32| {
        ui.act(move |app| app.inspector = PaneState::new(width).range(320.0, 900.0));
        ui.pause();
    };
    let (mut ui, ..) = shell();
    ui.resize(1600.0, 900.0);
    wide(&mut ui, 900.0);
    until(&mut ui, "the fit", fits);
    let line = "error: deploy failed because the bucket name is already taken by ANOTHER-ACCOUNT";
    run(&mut ui, &format!("clear; echo '{line}'; exit 3"));
    until(&mut ui, "the end", |app| {
        !app.features.terminal.current().unwrap().1.shell.running
    });
    wide(&mut ui, 380.0);
    ui.resize(1000.0, 700.0);
    ui.pause();
    let solid = |words: &str| words.replace(' ', "");
    ui.snap("terminal-ended-narrow");
    let rows = in_sight(ui.app());
    assert!(solid(&rows.concat()).contains(&solid(line)), "{rows:#?}");
    ui.resize(1600.0, 900.0);
    wide(&mut ui, 900.0);
    assert!(in_sight(ui.app()).iter().any(|row| row == line));
}

#[test]
fn a_shorter_panel_reaches_text_below_the_caret() {
    let shift = Mods {
        shift: true,
        ..NONE
    };
    for start in ["", r"\033[?1049h"] {
        let (mut ui, ..) = shell();
        ui.resize(1240.0, 900.0);
        until(&mut ui, "the fit", fits);
        run(
            &mut ui,
            &format!(
                r"stty -echo; printf '{start}\033[2J\033[H'; seq 101 130; printf '\033[3;1H'; cat"
            ),
        );
        until(&mut ui, "the rows and the caret", |app| {
            let screen = &app.features.terminal.current().unwrap().1.screen;
            shows(app, "130") && screen.caret_at() == Some((0, 2))
        });
        ui.server.stop();
        ui.until("the drop", |app| !app.live && app.stream_failure.is_some());
        ui.resize(1240.0, 480.0);
        ui.pause();
        focus(&mut ui);
        let first = in_sight(ui.app());
        assert!(first.contains(&"103".to_owned()), "the caret: {first:?}");
        let mut seen = std::collections::BTreeSet::from_iter(first.clone());
        for step in [Key::PageDown, Key::PageDown, Key::PageDown] {
            key(&mut ui, step, shift);
            seen.extend(in_sight(ui.app()));
        }
        for step in [Key::PageUp, Key::PageUp, Key::PageUp] {
            key(&mut ui, step, shift);
            seen.extend(in_sight(ui.app()));
        }
        for row in 101..=130 {
            assert!(seen.contains(&row.to_string()), "{start} {row}: {seen:?}");
        }
        ui.snap("terminal-caret-above");
    }
}

#[test]
fn the_wheel_scrolls_an_ended_full_screen_program() {
    let (mut ui, ..) = shell();
    ui.resize(1240.0, 900.0);
    until(&mut ui, "the fit", fits);
    run(
        &mut ui,
        r"printf '\033[?1049h\033[?1000h\033[2J\033[H'; seq 101 130; exit 1",
    );
    until(&mut ui, "the end", |app| {
        !app.features.terminal.current().unwrap().1.shell.running
    });
    ui.resize(1240.0, 480.0);
    ui.pause();
    assert!(!in_sight(ui.app()).contains(&"101".to_owned()));
    let (x, y) = middle(&mut ui);
    let mut wheel = WheelEvent::default();
    (wheel.x, wheel.y, wheel.dy, wheel.precise) = (x, y, 900.0, true);
    ui.rt().wheel_event(wheel);
    ui.pause();
    assert!(in_sight(ui.app()).contains(&"101".to_owned()));
}

#[test]
fn composing_shows_after_scrolling_back() {
    let (mut ui, ..) = shell();
    expect(&mut ui, "seq 1 200", "200");
    focus(&mut ui);
    let shift = Mods {
        shift: true,
        ..NONE
    };
    key(&mut ui, Key::PageUp, shift);
    ui.pause();
    ui.rt().update(|app, tx| {
        let composing = Ime::Preedit("にほん".into(), None, vec![]);
        assert!(super::input::on_ime(app, &composing, tx));
    });
    ui.settle();
    assert!(ui.tree().contains("にほん"));
}

/// Offline, one banner says so, and leaves room for everything else.
#[test]
fn a_small_window_keeps_its_room_offline() {
    let (mut ui, ..) = shell();
    ui.resize(760.0, 480.0);
    until(&mut ui, "the fit", fits);
    ui.server.stop();
    ui.until("the drop", |app| !app.live && app.stream_failure.is_some());
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    until(&mut ui, "both failures", |app| {
        let session = app.features.terminal.current().unwrap().1;
        session.failure.is_some() && app.features.transcript.failure.is_some()
    });
    ui.pause();
    let all = ui.rt().elements();
    let tall = |key: &str| {
        let found = all.iter().find(|e| e.key.as_deref() == Some(key));
        found.unwrap().rect[3]
    };
    ui.snap("terminal-offline-small");
    assert!(tall("transcript-list") >= 100.0);
    assert!(tall("term-area") >= 200.0);
    assert!(!ui.tree().contains("reachable"));
    ui.audit();
}

/// Every line that can be scrolled to in a panel of this size.
fn reach(screen: &mut Screen, fits: Size) -> (Vec<String>, Vec<String>) {
    use alacritty_terminal::index::{Column, Line, Point};
    let view = |screen: &Screen| -> Vec<String> {
        let above = screen.above(Some(fits));
        let last = Column(usize::from(screen.size().columns) - 1);
        (above..screen.size().rows.min(above + fits.rows))
            .map(|row| {
                let line = Line(i32::from(row) - screen.offset() as i32);
                let text = screen
                    .term
                    .bounds_to_string(Point::new(line, Column(0)), Point::new(line, last));
                text.trim_end().to_owned()
            })
            .collect()
    };
    screen.latest();
    let first = view(screen);
    let mut all = vec![];
    for _ in 0..7000 {
        all.extend(view(screen));
        let before = screen.back(Some(fits));
        screen.scroll(1, Some(fits));
        if screen.back(Some(fits)) == before {
            break;
        }
    }
    (first, all)
}

#[test]
fn wrap_keeps_text_above_a_low_caret() {
    let mut blank = vec![];
    for hide in ["", "\x1b[?25l"] {
        for (tail, columns, rows) in [
            ("\r\n".repeat(25), 80, 10),
            ("\r\n".repeat(25), 30, 10),
            ("\x1b[29;1H".to_owned(), 30, 10),
            ("\x1b[29;1H".to_owned(), 80, 30),
            ("\x1b[29;1H".to_owned(), 81, 40),
        ] {
            let mut screen = Screen::new(Size {
                columns: 80,
                rows: 30,
            });
            screen.feed(b"error: it failed\r\nbecause of this", false);
            screen.feed(tail.as_bytes(), false);
            screen.feed(hide.as_bytes(), false);
            let fits = Size { columns, rows };
            screen.wrap(fits);
            let (first, all) = reach(&mut screen, fits);
            assert!(
                all.iter().any(|row| row.contains("error: it failed")),
                "{all:?}"
            );
            if !hide.is_empty() && first.iter().all(|row| row.is_empty()) {
                blank.push((tail.len(), columns, rows));
            }
        }
    }
    assert!(blank.is_empty(), "nothing in sight at first: {blank:?}");
}

#[test]
fn an_ended_shells_words_stay_in_sight_when_the_panel_changes() {
    let (mut ui, ..) = shell();
    ui.resize(1240.0, 900.0);
    until(&mut ui, "the fit", fits);
    run(
        &mut ui,
        r#"clear; exec sh -c 'echo error: it failed; printf "\033[38;1H"; exit 3'"#,
    );
    until(&mut ui, "the end", |app| {
        !app.features.terminal.current().unwrap().1.shell.running
    });
    ui.pause();
    let before = in_sight(ui.app());
    assert!(before.iter().any(|row| row == "error: it failed"));
    ui.resize(1240.0, 480.0);
    ui.pause();
    let after = in_sight(ui.app());
    ui.resize(1240.0, 900.0);
    ui.pause();
    let again = in_sight(ui.app());
    assert!(after.iter().any(|row| !row.is_empty()), "nothing in sight");
    assert!(
        again.iter().any(|row| row == "error: it failed"),
        "tall again"
    );
}

#[test]
fn wrap_near_the_limit_keeps_the_oldest_lines() {
    let mut screen = Screen::new(Size {
        columns: 80,
        rows: 30,
    });
    for line in 0..4000 {
        let words = format!("line {line} {}", "x".repeat(60));
        screen.feed(format!("{words}\r\n").as_bytes(), false);
    }
    screen.feed(b"\x1b[?25l", false);
    screen.wrap(Size {
        columns: 30,
        rows: 30,
    });
    screen.wrap(Size {
        columns: 80,
        rows: 30,
    });
    let fits = Size {
        columns: 80,
        rows: 30,
    };
    let (_, all) = reach(&mut screen, fits);
    assert!(
        all.iter().any(|row| row.starts_with("line 0 ")),
        "lost the first lines"
    );
}

/// Programs that draw a caret of their own hide the terminal's.
#[test]
fn text_is_composed_in_a_program_that_hides_the_caret() {
    for hide in ["", r"\033[?25l"] {
        let (mut ui, ..) = shell();
        run(&mut ui, &format!(r"clear; printf '{hide}ask> '; cat"));
        until(&mut ui, "the prompt", |app| {
            text(app).starts_with("ask>")
                && mode(app).contains(TermMode::SHOW_CURSOR) == hide.is_empty()
        });
        focus(&mut ui);
        ui.rt().update(|app, tx| {
            let composing = Ime::Preedit("にほん".into(), None, vec![]);
            assert!(super::input::on_ime(app, &composing, tx));
        });
        ui.settle();
        assert!(ui.rt().ime_area().is_some(), "{hide}");
        assert!(ui.tree().contains("にほん"), "{hide}");
    }
}

#[test]
fn an_ended_terminal_keeps_its_last_lines_in_a_wider_panel() {
    let wide = |ui: &mut Ui, width: f32| {
        ui.act(move |app| app.inspector = PaneState::new(width).range(320.0, 900.0));
        ui.pause();
    };
    let (mut ui, ..) = shell();
    ui.resize(1600.0, 900.0);
    wide(&mut ui, 420.0);
    until(&mut ui, "the fit", fits);
    let long = "pulling layer after layer of an image with quite a long name on one line, which goes on to say how much is still to come";
    // As a progress display leaves it, with the caret back up to draw again.
    let script = format!(
        "seq 1 100; exec sh -c 'printf \"a {long}\\nb {long}\\nc {long}\\nERROR: nothing was SAVED\"; printf \"\\033[5A\\r\"; exit 1'"
    );
    run(&mut ui, &script);
    until(&mut ui, "the end", |app| {
        !app.features.terminal.current().unwrap().1.shell.running
    });
    for width in [420.0, 640.0, 420.0] {
        wide(&mut ui, width);
        let rows = in_sight(ui.app()).concat();
        assert!(rows.contains("SAVED"), "{width}: {rows}");
    }
}

/// A program can ask when the terminal gets and loses focus. Nobody typed that.
#[test]
fn leaving_a_terminal_offline_isnt_typing() {
    let (mut ui, ..) = shell();
    run(&mut ui, r"printf '\033[?1004h'; cat");
    until(&mut ui, "the mode", |app| {
        mode(app).contains(TermMode::FOCUS_IN_OUT)
    });
    focus(&mut ui);
    until(&mut ui, "the report", |app| {
        !app.features.terminal.current().unwrap().1.busy()
    });
    ui.server.stop();
    ui.until("the drop", |app| !app.live && app.stream_failure.is_some());
    let ctrl = Mods { ctrl: true, ..NONE };
    key(&mut ui, Key::Tab, ctrl);
    ui.pause();
    assert!(!ui.tree().contains("Input may not have arrived"));
}

fn grid(ui: &mut Ui) -> [f32; 4] {
    let id = id(ui);
    let name = format!("term-screen-{id}");
    let elements = ui.rt().elements();
    elements
        .iter()
        .find(|e| e.key.as_deref() == Some(&*name))
        .unwrap()
        .rect
}

/// Select by dragging past the top, holding still there.
#[test]
fn dragging_past_the_edge() {
    let (mut ui, ..) = shell();
    ui.rt().poll = crate::shell::spec().poll;
    run(&mut ui, "clear; seq 1000 1300");
    until(&mut ui, "rows", |app| shows(app, "1300"));
    ui.pause();
    let [x, y, _, h] = grid(&mut ui);
    let (cx, cy) = (x + 30.0, y + h / 2.0);
    ui.rt().pointer_move(cx, cy);
    ui.rt().pointer_down(cx, cy);
    ui.rt().pointer_move(cx, y - 20.0);
    ui.settle();
    let offset = |ui: &mut Ui| {
        let (_, session) = ui.app().features.terminal.current().unwrap();
        session.screen.offset()
    };
    let first = offset(&mut ui);
    until(&mut ui, "more lines", |app| {
        app.features.terminal.current().unwrap().1.screen.offset() > first + 10
    });
    ui.snap("terminal-drag-past");
    // Back inside, it stays.
    ui.rt().pointer_move(cx, y + 40.0);
    ui.settle();
    let stopped = offset(&mut ui);
    std::thread::sleep(std::time::Duration::from_millis(200));
    ui.pause();
    assert_eq!(offset(&mut ui), stopped);
    ui.rt().pointer_up(cx, y + 40.0);
    ui.settle();
    let words = ui
        .app()
        .features
        .terminal
        .current()
        .unwrap()
        .1
        .screen
        .selected();
    assert!(words.unwrap().lines().count() > 10);
}

/// Drag the thumb of the scrollback.
#[test]
fn dragging_the_thumb() {
    let (mut ui, ..) = shell();
    run(&mut ui, "clear; seq 1000 1300");
    until(&mut ui, "rows", |app| shows(app, "1300"));
    let id = id(&mut ui);
    ui.act(move |app| {
        let fits = app.features.terminal.size;
        app.features
            .terminal
            .sessions
            .get_mut(&id)
            .unwrap()
            .screen
            .scroll(100, fits);
    });
    ui.pause();
    ui.snap("thumb");
    let all = ui.rt().elements();
    let [x, y, w, h] = all
        .iter()
        .find(|e| e.path.ends_with("term-thumb"))
        .unwrap()
        .rect;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let before = ui
        .app()
        .features
        .terminal
        .current()
        .unwrap()
        .1
        .screen
        .offset();
    ui.rt().pointer_move(cx, cy);
    ui.rt().pointer_down(cx, cy);
    for n in 0..20 {
        ui.rt().pointer_move(cx, cy - n as f32 * 4.0);
        ui.rt().frame(1.0 / 60.0);
    }
    ui.rt().pointer_up(cx, cy - 80.0);
    ui.settle();
    let after = ui
        .app()
        .features
        .terminal
        .current()
        .unwrap()
        .1
        .screen
        .offset();
    let selected = ui
        .app()
        .features
        .terminal
        .current()
        .unwrap()
        .1
        .screen
        .selected();
    assert!(selected.is_none(), "it selected text");
    assert!(after > before + 20, "{before} {after}");
}

fn on_session(ui: &mut Ui, change: impl FnOnce(&mut super::session::Session)) {
    ui.act(|app| {
        let state = &mut app.features.terminal;
        let id = state.selected.clone().unwrap();
        change(state.sessions.get_mut(&id).unwrap());
    });
}

#[test]
fn troubles_leave_room_for_the_shell_and_each_button() {
    let (mut ui, folder, proxy, _net) = lossy();
    let _ = folder;
    ui.resize(760.0, 480.0);
    ui.act(|app| {
        app.inspector = PaneState::new(320.0).range(320.0, 900.0);
    });
    ui.pause();
    write(&mut ui, "echo hello");
    until(&mut ui, "the command", |app| {
        text(app).contains("echo hello")
    });
    proxy.lose_replies(true);
    key(&mut ui, Key::Enter, NONE);
    until(&mut ui, "the lost reply", held);
    proxy.lose_replies(false);
    ui.pause();
    ui.snap("term-held");
    on_session(&mut ui, |session| session.gap = Some(Gap::Skipped));
    ui.pause();
    ui.snap("term-held-gap");
    for name in ["Retry same input", "Continue without it", "Hide this note"] {
        ui.rt().focus_by_role("button", name);
        ui.settle();
        ui.pause();
        let part = ui.in_sight();
        assert!(part > 0.9, "{name} shows {part}");
    }
}

/// The question names the project without hidden characters.
#[test]
fn consent_spells_out_the_project() {
    let mut ui = Ui::start();
    let long = format!("safe\u{202E}{}", "name-without-spaces-".repeat(5));
    let project = ui.project("sample");
    beside(&mut ui, Some(&project));
    ui.until("the project", |app| !app.shared.projects.is_empty());
    ui.act(|app| app.shared.projects[0].name = long.clone());
    ui.resize(760.0, 480.0);
    ui.pause();
    ui.snap("term-consent");
    assert!(
        !ui.tree().contains('\u{202E}'),
        "the name is written as it is"
    );
}
