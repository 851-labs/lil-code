//! The window: sidebar, main area, side panel, dialogs and recovery.

use crate::ui::{Aside as _, Says as _};
use crate::{
    App, Pane, Route, Section,
    app::{Confirm, Notice},
    features::{
        self, accounts, changes, composer, connection, devices, files, sidebar, terminal, tools,
        transcript, work,
    },
    keychain::Keychain,
    ui,
};
use rune::{
    AppSpec, Cx, El, Key, KeyEvent, LiveRegion, QuitResponse, Shadow, Tx, Waker, col, row, text,
};
use rune_kit::{
    Button, ButtonVariant, Callout, CheckboxColors, ControlSize, Dialog, DialogMetrics, IconButton,
    IconButtonVariant, Kit, RadioLook, SegmentedControl, SwitchLook, Toast, ToastRegion,
    shell::{self, SidebarRow, SidebarToggle, SplitView, Toolbar},
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

/// How long a notice stays.
const NOTICE_SECONDS: f64 = 6.0;
/// The narrowest side panel that fits its tabs.
pub const PANEL_MIN: f32 = 348.0;
/// The narrowest useful conversation.
pub const MAIN_MIN: f32 = 280.0;
/// The margin around the conversation where no column is open.
pub const FRAME: f32 = 8.0;

pub fn spec() -> AppSpec<App> {
    AppSpec {
        min_size: Some((760.0, 480.0)),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Lil Code", (1240.0, 800.0), init, view)
    }
}

/// Private app data, separate from the Mac app's.
fn data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Lil Code Rune")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map_or_else(|| home.join(".local/share"), PathBuf::from)
            .join("lil-code-rune")
    }
}

/// Debug builds can run against a throwaway folder, with credentials kept in
/// memory, so trying the app never touches a real profile or keychain.
fn scratch() -> Option<PathBuf> {
    let dir = std::env::var_os("LIL_RUNE_SCRATCH")?;
    cfg!(debug_assertions).then(|| dir.into())
}

/// The server that `scripts/demo.py` started, in place of a saved token.
fn given() -> Keychain {
    let secrets = Keychain::memory();
    let var = |name| std::env::var(name).ok();
    if let (Some(url), Some(token)) = (var("LIL_CODE_URL"), var("LIL_CODE_TOKEN")) {
        connection::give(&secrets, &url, &token);
    }
    secrets
}

fn init() -> App {
    let (data, secrets) = match scratch() {
        Some(dir) => (dir, given()),
        None => (data_dir(), Keychain::system()),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build();
    match runtime {
        Ok(runtime) => App::new(runtime, data, Arc::new(secrets)),
        Err(error) => {
            eprintln!("Can’t start background work: {error}");
            std::process::exit(1);
        }
    }
}

fn setup(app: &mut App, waker: Waker) {
    app.link.set_wake(move || waker());
    // Snapshots and scripts never touch the person's server or credentials.
    if !rune::is_headless() {
        connection::launch(app);
    }
}

/// The notice that this place on the page is in.
fn notice_at(path: &str) -> Option<String> {
    let mut parts = path.split('/');
    let part = parts.find(|part| {
        *part == "stale" || part.starts_with("unresolved-") || part.starts_with("notice-")
    })?;
    Some(part.to_owned())
}

/// Do what finished work asked of the window.
pub fn pass_on(app: &mut App, tx: &mut Tx) {
    if let Some(branch) = app.branch.take() {
        let near = ["composer-box", "recovery", branch.from.as_str()];
        let near = tx.focused().is_none() || near.iter().any(|part| tx.focus_within(part));
        transcript::enter(app, branch, near);
    }
    transcript::follow_link(app, tx);
    // By its path, since a notice that was just closed still has focus here.
    let noticed = tx.focused_path().and_then(notice_at);
    let ended = std::mem::take(&mut app.give_back);
    let ended = |app: &App| app.noticed.as_ref().is_some_and(|at| ended.contains(at));
    match tx.focused_path() {
        Some(_) if noticed.is_some() => app.noticed = noticed,
        Some(_) if app.turned => {}
        Some(path) => {
            app.before = tx.focused().map(|key| (path.to_owned(), key.to_owned()));
            app.noticed = None;
        }
        // The page is only being rebuilt.
        None if app.back.is_some() => {}
        // The notice that had it just ended.
        None if ended(app) => {}
        // They let go of it, or it went without a press.
        None => {
            app.before = None;
            app.noticed = None;
        }
    }
    app.turned = false;
    // Only from that notice. Someone who's on another one stays there.
    if ended(app) {
        app.noticed = None;
        if let Some((path, key)) = app.before.clone() {
            focus_at(tx, &path, key);
        } else if let Some(key) = app.section_key() {
            ui::land(tx, key, true);
        } else {
            tx.blur();
        }
    }
    // The side panel goes away by itself with its subject. Focus would then
    // move to the message box, and take what's typed into a shell with it.
    let blurred = tx.focus_within("panel") && !app.paneled();
    if blurred {
        tx.blur();
    }
    come_back(app, tx);
    if let Some(key) = app.focus.take() {
        app.back = None;
        ui::land(tx, key, true);
    }
    if let Some((key, parts)) = app.follow.take()
        && (tx.focused().is_none() || parts.iter().any(|part| tx.focus_within(part)))
    {
        ui::land(tx, key, true);
    }
    for (key, from) in std::mem::take(&mut app.leave) {
        if from.iter().any(|part| tx.focus_within(part)) {
            ui::land(tx, key, true);
        }
    }
    if let Some((from, to)) = &app.heir
        && !tx.focus_within(from.as_str())
    {
        if tx.focused().is_none() {
            ui::land(tx, to.clone(), true);
        }
        app.heir = None;
    }
    match app.tabbed {
        Some(_) if tx.focused().is_some() => app.tabbed = None,
        Some((back, since)) if since.elapsed() >= TAB => {
            app.tabbed = None;
            if back {
                tx.focus_previous_in(terminal::WINDOW, true);
            } else {
                tx.focus_next_in(terminal::WINDOW, true);
            }
        }
        _ => {}
    }
    app.features.transcript.answering &= tx.focus_within(transcript::ASKING);
    // More above the message box pushes it down, while someone types in it.
    let above = (composer::waiting(app), transcript::asks(app));
    if std::mem::replace(&mut app.above, above) != above
        && let Some(key) = composer::typing(app, tx)
    {
        tx.scroll_into_view(key);
    }
    if let Some(key) = app.reveal.take() {
        tx.scroll_into_view(key);
    }
    if let Some(part) = app.keep.take()
        && tx.focus_within(part)
        && let Some(key) = tx.focused().map(str::to_owned)
    {
        tx.scroll_into_view(key);
    }
    work::dates(app, tx);
    for words in std::mem::take(&mut app.say) {
        tx.announce(words, LiveRegion::Polite);
    }
}

/// How long a page may take to show what had focus before a reconnection.
const BACK: Duration = Duration::from_secs(10);

/// Give focus back to what had it, once its page is read again. Never take it
/// from something else.
fn come_back(app: &mut App, tx: &mut Tx) {
    // Someone pressed Tab, which asked for focus already.
    if app.tabbed.is_some() {
        app.back = None;
        return;
    }
    let Some(back) = &mut app.back else { return };
    let since = *back.since.get_or_insert_with(Instant::now);
    let here = tx.focused_path();
    let Some((path, key)) = back.to.clone() else {
        back.to = here.zip(tx.focused()).map(|(p, k)| (p.into(), k.into()));
        if back.to.is_some() {
            tx.wake_after(TAB);
        } else {
            app.back = None;
        }
        return;
    };
    let over = since.elapsed() >= BACK;
    let opener = opener(app, &path);
    let Some(back) = &mut app.back else { return };
    match here {
        Some(here) if here == path => {
            back.clicked = false;
            if back.gone || over {
                app.back = None;
                return;
            }
        }
        Some(_) => {
            app.back = None;
            return;
        }
        // It was still there, so they let go of it.
        None if back.clicked && !back.gone => {
            app.back = None;
            return;
        }
        None if over => {
            app.back = None;
            app.say
                .push("Connected again. What you were using isn’t open any more.".into());
            return;
        }
        None => {
            back.gone = true;
            if let Some(opener) = opener {
                app.back = None;
                ui::land(tx, opener, true);
                return;
            }
            focus_at(tx, &path, key);
        }
    }
    tx.wake_after(TAB);
}

/// Give this focus if it's there now. Keys repeat, so ask for the one in the
/// same place.
fn focus_at(tx: &mut Tx, path: &str, key: String) {
    let place = path.rsplit_once('/').map_or("", |(place, _)| place);
    tx.focus_in_path(place, key.clone(), true);
    tx.scroll_into_view(key);
}

/// What opens this again, if it closed with the connection.
fn opener(app: &App, path: &str) -> Option<String> {
    let mut parts = path.split('/').skip(1);
    let layer = parts.next()?;
    if layer == "organize-menu-menu" {
        return Some("sidebar-organize".into());
    }
    if layer.starts_with("task-start-popover") {
        return Some("task-start-picker".into());
    }
    if let Some(select) = layer.strip_suffix("-content") {
        return Some(format!("{select}-trigger"));
    }
    // An edit nobody changed isn't kept.
    let prompt = parts.find_map(|part| part.strip_prefix("queue-editor-"))?;
    (!composer::edits(app, prompt)).then(|| format!("queue-start-edit-{prompt}"))
}

/// The least of a conversation that stays in view, and of one that asks.
const LOG: f32 = 96.0;
const ASK: f32 = 244.0;
/// The least of the message box and the queue.
const BOX: f32 = 96.0;
/// About what the title, the banner and one unconfirmed action take.
const TITLE: f32 = 60.0;
const BANNER: f32 = 72.0;
const NOTICE: f32 = 146.0;
/// The buttons of a lone notice and two lines of its words.
const BRIEF: f32 = 112.0;

/// How long a Tab may take to land before it goes on elsewhere.
const TAB: Duration = Duration::from_millis(50);

pub fn poll(app: &mut App, now: f64, tx: &mut Tx) -> bool {
    let mut changed = app.poll();
    changed |= terminal::pull(app, tx);
    pass_on(app, tx);
    if app.heir.is_some() && changed {
        // Look again once the change is drawn.
        tx.wake_after(TAB);
    }
    for notice in &mut app.notices {
        if notice.pointed || notice.focused {
            // Someone is reading it or about to close it.
            notice.until = None;
        } else if notice.until.is_none() {
            notice.until = Some(now + NOTICE_SECONDS);
            tx.wake_after(Duration::from_secs_f64(NOTICE_SECONDS));
        }
    }
    let before = app.notices.len();
    app.notices
        .retain(|notice| notice.until.is_none_or(|until| until > now));
    changed |= app.notices.len() != before;
    changed
}

/// Remember which part of the window has keyboard focus.
fn part(el: El, key: String) -> El {
    let name = key.clone();
    el.key(key)
        .on_focus_within_change(move |app: &mut App, within, _: &mut Tx| {
            if within {
                app.part = Some(name.clone());
            }
        })
}

fn on_key(app: &mut App, key: &KeyEvent, tx: &mut Tx) -> bool {
    if app.api.is_none() || app.confirm.is_some() {
        return false;
    }
    // Nothing has focus, so go on where it was instead of from the top.
    if key.key == Key::Tab
        && tx.focused().is_none()
        && !(key.mods.ctrl || key.mods.alt || key.mods.cmd)
        && let Some(part) = app.part.take()
    {
        if key.mods.shift {
            tx.focus_previous_in(part, true);
        } else {
            tx.focus_next_in(part, true);
        }
        app.tabbed = Some((key.mods.shift, Instant::now()));
        tx.wake_after(TAB);
        return true;
    }
    // A dialog has words or a token in it that these would lose.
    if accounts::editing(app) || connection::shown(app).is_some() {
        return false;
    }
    let action = accounts::command(app, key);
    if action.is_none() {
        let id = accounts::place(app, key).and_then(|place| sidebar::listed(app).nth(place));
        return match id.map(str::to_owned) {
            Some(id) => {
                app.open_thread(id);
                settle(app, tx);
                true
            }
            None => false,
        };
    }
    match action {
        Some(accounts::Action::NewThread) => {
            app.go(Route::New);
            tx.focus_when_shown("composer-text", false);
        }
        Some(accounts::Action::Next) => step(app, true, tx),
        Some(accounts::Action::Previous) => step(app, false, tx),
        Some(accounts::Action::Back) => {
            if app.back() {
                settle(app, tx);
            }
        }
        Some(accounts::Action::Forward) => {
            if app.forward() {
                settle(app, tx);
            }
        }
        Some(accounts::Action::Settings) => {
            app.go(Route::Settings(Section::General));
            settle(app, tx);
        }
        Some(accounts::Action::Sidebar) if app.crowded() => app.inspector.set_open(false),
        Some(accounts::Action::Sidebar) => app.sidebar_pane.toggle(),
        Some(accounts::Action::Panel) if app.inspector.is_open() => app.inspector.set_open(false),
        Some(accounts::Action::Panel) => app.show_pane(app.pane),
        None => return false,
    }
    true
}

/// Open the conversation below or above the open one, as listed.
fn step(app: &mut App, down: bool, tx: &mut Tx) {
    let ids: Vec<_> = sidebar::listed(app).collect();
    let here = ids.iter().position(|id| Some(*id) == app.thread_id());
    let next = match (here, down) {
        (Some(here), true) => ids.get(here + 1),
        (Some(here), false) => here.checked_sub(1).and_then(|place| ids.get(place)),
        (None, true) => ids.first(),
        (None, false) => ids.last(),
    };
    if let Some(id) = next.map(|id| (*id).to_owned()) {
        app.open_thread(id);
        settle(app, tx);
    }
}

/// After moving by keyboard, say where that led and put the keyboard there.
fn settle(app: &mut App, tx: &mut Tx) {
    let (name, key) = match &app.route {
        Route::New => ("New conversation".into(), "composer-text".into()),
        Route::Thread(_) => (
            app.thread()
                .map_or_else(|| "Conversation".into(), |t| ui::visible(&t.title)),
            "composer-text".into(),
        ),
        Route::Settings(section) => {
            let name = Section::ALL.iter().find(|(item, _)| item == section);
            let name = name.map_or("Settings", |(_, name)| name);
            (format!("{name} settings"), format!("settings-tab-{name}"))
        }
    };
    app.say.push(name);
    tx.focus_when_shown(key, tx.by_keys());
}

/// Asked when the window closes or the app quits.
pub fn on_quit(app: &mut App, _: &mut Tx) -> QuitResponse {
    if may_quit(app) {
        QuitResponse::Quit
    } else {
        QuitResponse::Defer
    }
}

/// Ask first when quitting would lose edits that aren't saved.
pub fn may_quit(app: &mut App) -> bool {
    let Some(typed) = features::unsaved(app) else {
        return true;
    };
    app.ask(Confirm {
        title: "Quit without saving?".into(),
        body: format!("You’ll lose {typed}. The server and its work keep running."),
        action: "Quit without saving".into(),
        danger: true,
        run: Box::new(|app| app.quitting = true),
    });
    false
}

fn kit(dark: bool) -> Kit {
    let mut k = Kit::neutral(dark);
    // Escape closes a calendar from its own buttons too.
    k.popover_escape = true;
    // The built-in close button is too small to hit comfortably, and a dark
    // dialog needs an edge to stand out from the page.
    k.metrics.dialog = Some(DialogMetrics {
        close_button_size: Some(ControlSize::Regular),
        border_width: 1.0,
        ..DialogMetrics::kit(&k)
    });
    if dark {
        // Badges put this on a lighter fill, where it was hard to read.
        k.c.text_muted = k.c.text_muted.mix(k.c.text_base, 0.25);
        // So were blue words on the chosen row.
        k.c.text_accent = k.c.text_accent.mix(k.c.text_base, 0.2);
    } else {
        // Blue words were too faint, and quiet ones on the chosen row.
        k.c.text_accent = k.c.info.fg.mix(k.c.text_base, 0.35);
        k.c.text_muted = k.c.text_muted.mix(k.c.text_base, 0.5);
        k.c.bg_accent = k.c.bg_accent.mix(k.c.text_base, 0.15);
        // Badges and small red words were a little too faint.
        k.c.danger.fg = k.c.danger.fg.mix(k.c.text_base, 0.15);
        k.c.success.fg = k.c.success.fg.mix(k.c.text_base, 0.15);
        k.c.warning.fg = k.c.warning.fg.mix(k.c.text_base, 0.15);
        // The knob of a switch that's off was white on white.
        k.c.knob = k.c.text_muted;
    }
    // Diffs write file modes and line ranges in this.
    k.c.text_faint = k.c.text_muted;
    // Controls that are off need an edge that's easy to see in both themes.
    k.metrics.checkbox = Some(CheckboxColors {
        fill: k.c.bg_accent,
        border: k.c.bg_accent,
        mark: k.c.text_contrast,
        unchecked_border: Some(k.c.text_muted),
        ..CheckboxColors::kit(&k)
    });
    k.metrics.radio_look = Some(RadioLook {
        border_width: 1.0,
        unchecked_border: Some(k.c.text_muted),
        ..RadioLook::kit(&k)
    });
    k.metrics.switch_look = Some(SwitchLook {
        track_border: 1.0,
        track_border_off: k.c.text_muted,
        ..SwitchLook::kit(&k)
    });
    // So do fields, which can sit on a page of their own color.
    k.elevation = k.elevation.clone().with_input(vec![Shadow {
        x: 0.0,
        y: 0.0,
        blur: 0.0,
        spread: 1.0,
        color: ui::edge(&k),
        inset: false,
    }]);
    // Small text also wraps, and its own lines are too tight for that.
    k.ty.small = k.ty.small.lh(15.0);
    k.ty.small_medium = k.ty.small_medium.lh(15.0);
    k
}

pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    app.window.set(cx.window_width());
    app.height.set(cx.window_height());
    // When a control goes away, whatever comes next must not get the press
    // meant for it. Work that ends says where focus goes, through `follow`.
    cx.no_focus_rescue();
    let dark = match app.shared.preferences.as_ref().map(|p| p.theme.as_str()) {
        Some("dark") => true,
        Some("light") => false,
        _ => cx.system_dark(),
    };
    let k = &kit(dark);
    // Rune's own ring is too faint to follow.
    cx.focus_ring(2.0, 0.0, k.c.border_focus);
    let mut layer = vec![];
    let body = if app.api.is_some() {
        window(app, k, cx, &mut layer)
    } else {
        col()
            .w_full()
            .h_full()
            .fill(k.c.bg_base)
            .child(connection::setup(app, k, cx, &mut layer))
    };
    confirm(app, k, &mut layer);
    notices(app, k, &mut layer);
    let root = rune_kit::root(body, layer);
    root.on_any_press(|app: &mut App, _, _, tx: &mut Tx| match &mut app.back {
        Some(back) => back.clicked = true,
        None => tx.live_only(),
    })
}

fn window(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let banner = banner(app, k);
    let height = cx.window_height();
    let recovery = recovery(app, k, height);
    let taken = match (&banner, &recovery) {
        (None, None) => 0.0,
        (Some(_), None) => BANNER,
        (None, Some(_)) => room(app, height),
        (Some(_), Some(_)) => BANNER + room(app, height),
    };
    let ask = (height - TITLE - taken - BOX).clamp(LOG, ASK);
    let (title, main) = match &app.route {
        Route::New => ("New conversation", composer::new_thread(app, k, cx, layer)),
        Route::Thread(_) => (
            app.thread().map_or("Conversation", |t| t.title.as_str()),
            // Its own key keeps it, its place and its focus when a notice
            // comes or goes above it.
            col()
                .key("conversation")
                .w_full()
                .h_full()
                .child(
                    transcript::view(app, k, cx, layer)
                        .grow(1.0)
                        .shrink()
                        // What waits for an answer has to be seen first, as far
                        // as that leaves the message box in the window.
                        .min_h(if transcript::asks(app) { ask } else { LOG }),
                )
                .child(
                    col()
                        .key("composer-room")
                        .w_full()
                        .shrink()
                        .min_h(0.0)
                        .scroll(rune::ScrollSpec::default())
                        .scroll_margin(ui::ROOM)
                        .child(composer::view(app, k, cx, layer)),
                ),
        ),
        Route::Settings(section) => (
            "Settings",
            settings(app, *section, k, cx, layer).key("settings-page"),
        ),
    };
    let main = col()
        .w_full()
        .h_full()
        .children(banner)
        .children(recovery)
        .child(main.grow(1.0).shrink().min_h(0.0));
    // Settings remembers its list and its page apart.
    let main = match app.route {
        Route::Settings(_) => main.key("main"),
        _ => part(main, "main".into()),
    };
    let mut toolbar = Toolbar::new().title(title);
    let open = app.inspector.is_open();
    let paneled = app.paneled();
    if paneled {
        toolbar = toolbar.trailing(
            IconButton::new(&shell::INSPECTOR)
                .variant(IconButtonVariant::GhostMuted)
                .expanded(open)
                .label(if open { "Hide panel" } else { "Show panel" })
                .on_press(|app: &mut App| {
                    if app.inspector.is_open() {
                        app.inspector.set_open(false);
                    } else {
                        app.show_pane(app.pane);
                    }
                })
                .build(k)
                .key("panel-toggle"),
        );
    }
    let side = part(
        col()
            .w_full()
            .h_full()
            .child(sidebar::view(app, k, cx, layer)),
        "side".into(),
    );
    let mut sidebar_pane = app.sidebar_pane;
    if app.crowded() {
        sidebar_pane.set_open(false);
    }
    let mut split = SplitView::new(main)
        .main_min_width(MAIN_MIN)
        .sidebar(&sidebar_pane, |app: &mut App| &mut app.sidebar_pane, side)
        .toolbar(toolbar)
        .titlebar_inset(cx.titlebar_inset())
        .frame_inset(FRAME)
        .toolbar_in_panel()
        .sidebar_padding(18.0, 10.0)
        .sidebar_toggle(
            SidebarToggle::new()
                .size(ControlSize::Large)
                .past_lights(16.0)
                .edge(18.0)
                .gap(4.0)
                .in_header(),
        )
        .reduced_motion(cx.is_reduced_motion());
    if paneled {
        let panel = panel(app, k, cx, layer);
        let shown = app.inspector.with_width(app.panel_width());
        split = split.inspector(&shown, |app: &mut App| &mut app.inspector, panel);
    }
    split.build(k)
}

fn panel(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let selected = Pane::ALL.iter().position(|(pane, _)| *pane == app.pane);
    let tabs = SegmentedControl::new(&Pane::ALL.map(|(_, name)| name), selected)
        .label("Panel")
        .fit()
        .on_pick(|app: &mut App, index: usize, _: &mut Tx| app.show_pane(Pane::ALL[index].0))
        .build(k)
        .key("panel-tabs");
    let body = if !app.inspector.is_open() {
        col().key("panel-closed")
    } else {
        match app.pane {
            Pane::Changes => changes::pane(app, k, cx, layer),
            Pane::Files => files::pane(app, k, cx, layer),
            Pane::Terminal => terminal::pane(app, k, cx, layer),
            Pane::Agents => work::pane(app, k, cx, layer),
        }
    };
    part(col(), "panel".into())
        .w_full()
        .h_full()
        .child(
            // Choosing another project for a new conversation is a new subject.
            col()
                .key(match app.route {
                    Route::New => format!("about-{}", app.on_project().unwrap_or_default()),
                    _ => "about".into(),
                })
                .h(0.0)
                .a11y_hidden()
                .on_mount(|app: &mut App, _: &mut Tx| {
                    if app.route == Route::New && app.inspector.is_open() {
                        app.show_pane(app.pane);
                    }
                }),
        )
        .child(row().key("panel-head").w_full().padding(10.0).child(tabs))
        .child(body.w_full().grow(1.0).shrink().min_h(0.0))
}

fn settings(app: &App, section: Section, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let mut nav = part(col(), "settings-nav".into())
        .role("navigation")
        .label("Settings")
        .w(136.0)
        .h_full()
        .py(20.0)
        .gap(2.0)
        .scroll(rune::ScrollSpec::default())
        .scroll_margin(ui::ROOM);
    for (item, name) in Section::ALL {
        let selected = item == section;
        nav = nav.child(
            SidebarRow::new(name)
                .height(30.0)
                .selected(selected)
                .on_select(move |app: &mut App, _| app.go(Route::Settings(item)))
                .build(k)
                .key(format!("settings-tab-{name}"))
                .focus_ring(2.0, -2.0, k.c.border_focus),
        );
    }
    let body = match section {
        Section::General => accounts::general(app, k, cx, layer),
        Section::Projects => sidebar::section(app, k, cx, layer),
        Section::Accounts => accounts::section(app, k, cx, layer),
        Section::Devices => devices::section(app, k, cx, layer),
        Section::Tasks => work::section(app, k, cx, layer),
        Section::Tools => tools::section(app, k, cx, layer),
        Section::Import => devices::import(app, k, cx, layer),
        Section::Connection => connection::section(app, k, cx, layer),
    };
    let page = col().w_full().max_w(720.0).padding(24.0).child(body);
    row().w_full().h_full().pl(12.0).child(nav).child(
        part(col(), format!("settings-{section:?}"))
            .h_full()
            .items_center()
            .child(page)
            .scroll(rune::ScrollSpec::default())
            .scroll_margin(ui::ROOM)
            .grow(1.0)
            .shrink()
            .min_w(0.0),
    )
}

/// Say when what's on screen may be out of date.
fn banner(app: &App, k: &Kit) -> Option<El> {
    if app.live {
        return None;
    }
    // A failed attempt to join the restarted server isn't repeated by itself.
    if app.stream_failure.is_some()
        && let Some(callout) = connection::stuck(app, k)
    {
        return Some(callout);
    }
    let (title, words) = if app.stream_failure.as_ref()?.is("forbidden") {
        (
            "Live updates are off",
            "This connection isn’t allowed to follow changes. Reopen a view to load it again.",
        )
    } else {
        (
            "Reconnecting",
            "Live updates stopped. What you see may be out of date.",
        )
    };
    Some(
        Callout::warning()
            .wrap_anywhere()
            .banner()
            .says(title, words)
            .build(k)
            .key("stale")
            .role("status"),
    )
}

/// The most that unconfirmed actions take. One alone shows its buttons, also
/// next to the side panel.
fn room(app: &App, height: f32) -> f32 {
    let alone = app.unresolved.len() == 1 && app.live;
    if alone && transcript::asks(app) {
        // What an approval is for matters more. The buttons stay in sight.
        return (height * 0.2).max(BRIEF);
    }
    (height * if alone { 0.42 } else { 0.3 }).max(NOTICE)
}

/// Actions whose outcome isn't known, oldest first.
fn recovery(app: &App, k: &Kit, height: f32) -> Option<El> {
    let shown = connection::shown(app);
    let mut entries = app.unresolved.iter();
    entries.find(|entry| shown != Some(&entry.item.request_id))?;
    let alone = app.unresolved.len() == 1;
    let mut list = col()
        .key("recovery")
        .w_full()
        .padding(12.0)
        .gap(8.0)
        // Many of them mustn't push the page out of the window.
        .max_h(room(app, height))
        .label("Unconfirmed actions")
        .role("group");
    if !alone {
        list = list
            .scroll(rune::ScrollSpec::default())
            .scroll_margin(ui::ROOM);
    }
    for entry in &app.unresolved {
        let id = &entry.item.request_id;
        if shown == Some(id) {
            continue;
        }
        let (retry, dismiss) = (id.clone(), id.clone());
        let mut words = entry.failure.as_ref().map_or_else(
            || match entry.item.confirmed {
                true => "This was done, but the app couldn’t show it at the time.".into(),
                false => "The app disconnected before this was confirmed.".into(),
            },
            |failure| ui::visible(&failure.to_string()),
        );
        if !words.ends_with(['.', '?', '!', '…']) {
            words.push('.');
        }
        // After access is renewed the server would run it a second time.
        let overtaken = app.overtaken(&entry.item);
        let moved = app.moved(&entry.item);
        let repeatable = !overtaken
            && !moved
            && app
                .api
                .as_ref()
                .is_some_and(|api| api.repeatable(&entry.item));
        let next = if repeatable && entry.item.confirmed {
            "Showing it doesn’t do it again."
        } else if repeatable && entry.item.method == "remote.thread.start" {
            "Check what happened before retrying. It would start in the project’s folder as it is on that device now."
        } else if repeatable {
            "Check what happened before retrying."
        } else if overtaken && !moved {
            "You made a newer choice about this, and retrying could undo it. Check what happened."
        } else if moved {
            match entry.item.place {
                lil_rune_core::Place::Unknown => {
                    "The app can’t tell which folder this was for, so it can’t be retried. Check what happened."
                }
                _ => {
                    "The project’s folder changed since, so it can’t be retried. Check what happened."
                }
            }
        } else {
            "Access was renewed since, so it can’t be retried safely. Check what happened."
        };
        let retry = repeatable.then(|| {
            ui::button(
                k,
                &format!("retry-{id}"),
                match (entry.retrying, entry.item.confirmed) {
                    (true, _) => "Retrying…",
                    (false, true) => "Show it",
                    (false, false) => "Retry same request",
                },
                ButtonVariant::Neutral,
                !entry.retrying,
                move |app, _| app.retry(&retry),
            )
            .aside()
            .description(ui::visible(&entry.item.label))
        });
        let actions = row().w_full().flex_wrap().gap(8.0).children(retry).child(
            ui::button(
                k,
                &format!("dismiss-{id}"),
                "I checked it",
                ButtonVariant::Ghost,
                !entry.retrying,
                move |app, _| {
                    app.checked(&dismiss);
                    app.after_notice(format!("unresolved-{dismiss}"));
                },
            )
            .aside()
            .description(ui::visible(&entry.item.label)),
        );
        let title = format!(
            "{}: {}",
            if entry.item.confirmed {
                "Not shown yet"
            } else {
                "Not confirmed"
            },
            ui::visible(&entry.item.label)
        );
        let note = Callout::warning()
            .wrap_anywhere()
            .says(title.clone(), format!("{words} {next}"))
            .build(k)
            .key("note")
            .role("alert");
        let mut words = col().key("words").w_full().child(note);
        // The same parts in the same places, so that another notice coming or
        // going leaves focus on these buttons.
        let mut card = col().key(format!("unresolved-{id}")).w_full().gap(8.0);
        if alone {
            // The words may scroll, but the buttons are always in sight.
            card = card.shrink().min_h(0.0);
            words = words
                .shrink()
                .min_h(0.0)
                .scroll(rune::ScrollSpec::default())
                .scroll_margin(ui::ROOM)
                .on_scroll_offset_state(|app: &mut App, at: rune::ScrollPos, tx| {
                    let clipped = at.max[1] > 0.5;
                    if std::mem::replace(&mut app.clipped, clipped) == clipped {
                        tx.live_only();
                    }
                });
            words = words.on_focus_within_change(|app: &mut App, within, _: &mut Tx| {
                app.reading = within;
            });
            // They keep focus even when the window grows enough to show all.
            if app.clipped || app.reading {
                // Something to scroll needs a way there from the keyboard.
                words = words.label(title).role("group").focusable(true).focus_ring(
                    2.0,
                    1.0,
                    k.c.border_focus,
                );
            }
        }
        list = list.child(card.child(words).child(actions.key("actions")));
    }
    Some(list)
}

fn confirm(app: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some(ask) = &app.confirm else { return };
    let variant = if ask.danger {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Contrast
    };
    let footer = row()
        .key("confirm-cancel-row")
        .gap(8.0)
        .child(ui::button(
            k,
            "confirm-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            true,
            |app, _| {
                app.confirm = None;
            },
        ))
        .child(
            Button::new(ask.action.clone())
                .variant(variant)
                .on_press(|app: &mut App, tx: &mut Tx| {
                    if let Some(ask) = app.confirm.take() {
                        (ask.run)(app);
                    }
                    // Asked for now, or the closing dialog would hand focus back.
                    if let Some(key) = app.focus.take() {
                        tx.focus_when_shown(key, tx.by_keys());
                    }
                    if app.quitting {
                        tx.quit();
                    }
                    if let Some(url) = app.open_link.take()
                        && tx.open_url(&url).is_err()
                    {
                        app.notify("Couldn’t open that link.");
                    }
                })
                .build(k)
                .key("confirm-action"),
        );
    Dialog::alert(format!("confirm-{}", app.asked), ask.title.clone())
        .open(true)
        .description(ask.body.clone())
        // The built-in header lets a long path run out of the dialog.
        .header(false)
        .child(
            col()
                .w_full()
                // Room for the buttons and an edge of the page around it.
                .max_h((app.height.get() - 140.0).max(200.0))
                .padding(16.0)
                .gap(6.0)
                .child(
                    text(ask.title.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .wrap_anywhere()
                        .w_full(),
                )
                .child(
                    // The buttons are in sight however long the words are.
                    ui::overflowing(
                        app,
                        k,
                        "confirm-words",
                        &ask.title,
                        (20.0, f32::INFINITY),
                        text(ask.body.clone())
                            .font(k.ty.ui.lh(20.0))
                            .color(k.c.text_muted)
                            .wrap_anywhere()
                            .w_full(),
                    ),
                )
                .children(app.overflow.contains("confirm-words").then(|| ui::more(k))),
        )
        .footer(footer)
        .width(420.0)
        .fit()
        .on_close(|app: &mut App| app.confirm = None)
        .build(k, layer);
}

fn hold_notice(app: &mut App, id: u64, change: impl FnOnce(&mut Notice)) {
    if let Some(notice) = app.notices.iter_mut().find(|notice| notice.id == id) {
        change(notice);
    }
}

/// Close one, and give focus to the next or to the page.
fn close_notice(app: &mut App, id: u64, tx: &mut Tx) {
    let within = tx.focus_within(format!("notice-{id}").as_str());
    app.notices.retain(|notice| notice.id != id);
    if !within {
        return;
    }
    if let Some(next) = app.notices.last() {
        tx.focus_when_shown(format!("notice-close-{}", next.id), tx.by_keys());
    } else {
        app.after_notice(format!("notice-{id}"));
    }
}

fn notices(app: &App, k: &Kit, layer: &mut Vec<El>) {
    if app.notices.is_empty() {
        return;
    }
    let mut region = ToastRegion::new();
    for notice in &app.notices {
        let id = notice.id;
        // A toast's own title can't break a long name.
        let words = text(notice.text.clone())
            .font(k.ty.ui_medium)
            .color(k.c.text_base)
            .w_full()
            .wrap_anywhere()
            .a11y_hidden();
        region = region.toast(
            Toast::custom(format!("notice-{id}"), words)
                // The toast's own close button is smaller than a comfortable target.
                .child(
                    row().child(
                        ui::button(
                            k,
                            &format!("notice-close-{id}"),
                            "Close notice",
                            ButtonVariant::Ghost,
                            true,
                            move |app, tx| close_notice(app, id, tx),
                        )
                        .aside(),
                    ),
                )
                .on_hover_change(move |app: &mut App, over, _| {
                    hold_notice(app, id, |notice| notice.pointed = over);
                })
                .on_focus_within_change(move |app: &mut App, within, _| {
                    hold_notice(app, id, |notice| notice.focused = within);
                })
                .build(k)
                .label(notice.text.clone())
                // Without this, a click reaches whatever the notice covers.
                .on_press(|_: &mut App| {}),
        );
    }
    layer.push(region.build(k));
}

#[cfg(test)]
mod tests {
    use crate::{app::Confirm, testing::Ui};
    use lil_rune_core::{
        connect_direct, fresh_id,
        protocol::{Access, Location, Receipt, StartThread, methods::THREAD_START},
        testing::{LossyProxy, Server},
    };
    use zeroize::Zeroizing;

    #[test]
    fn edges_and_quiet_words_are_easy_to_see_in_both_themes() {
        // Colors are already linear.
        let light = |c: rune::Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        for dark in [true, false] {
            let k = super::kit(dark);
            for page in [k.c.bg_base, k.c.layer_01] {
                let ratio = |c| {
                    let (a, b) = (light(c), light(page));
                    (a.max(b) + 0.05) / (a.min(b) + 0.05)
                };
                let (edge, words) = (ratio(crate::ui::edge(&k)), ratio(k.c.text_muted));
                assert!(edge >= 3.0, "edge {edge} dark {dark}");
                assert!(words >= 4.5, "words {words} dark {dark}");
                // The chosen row in a list under the pointer, the sidebar too.
                let row = rune_kit::over(k.c.pressed, page);
                let under = light(rune_kit::over(k.c.hover, row));
                for (name, words) in [("quiet", k.c.text_muted), ("blue", k.c.text_accent)] {
                    let words = light(words);
                    let ratio = (under.max(words) + 0.05) / (under.min(words) + 0.05);
                    assert!(ratio >= 4.5, "{name} on the chosen row {ratio} dark {dark}");
                }
                assert!(ratio(k.c.text_accent) >= 4.5, "blue dark {dark}");
            }
        }
    }

    #[test]
    fn a_confirmation_runs_only_when_accepted() {
        let mut ui = Ui::start();
        let ask = |app: &mut crate::App| {
            app.ask(Confirm {
                title: "Remove it?".into(),
                body: "This can’t be undone.".into(),
                action: "Remove".into(),
                danger: true,
                run: Box::new(|app| app.notify("Removed")),
            });
        };
        ui.act(ask);
        ui.press("button", "Cancel");
        assert!(ui.app().confirm.is_none() && ui.app().notices.is_empty());
        ui.act(ask);
        ui.snap("confirm");
        ui.press("button", "Remove");
        assert_eq!(ui.app().notices[0].text, "Removed");
    }

    #[test]
    fn a_confirmation_shows_a_long_path_whole() {
        let mut ui = Ui::start();
        let path = format!("/{}/end", "verylongfoldername".repeat(12));
        ui.act(move |app| {
            app.ask(Confirm {
                title: format!("Trust “{}”?", "name".repeat(30)),
                body: format!("Agents can read and change {path}"),
                action: "Trust folder".into(),
                danger: false,
                run: Box::new(|_| {}),
            });
        });
        ui.snap("confirm-long");
        // The dialog still says it all to assistive tools.
        assert!(ui.tree().contains("foldername/end"));
        assert!(ui.shows("alertdialog", &format!("Trust “{}”?", "name".repeat(30))));
        ui.press("button", "Cancel");
    }

    #[test]
    fn an_unconfirmed_action_waits_for_an_explicit_exact_retry() {
        let server = Server::start();
        let net = tokio::runtime::Runtime::new().unwrap();
        let proxy = net.block_on(LossyProxy::start(&server));
        let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
        let mut ui = Ui::with(server, move |server| {
            Box::pin(
                async move { connect_direct(&url, token, None, Some(server.dir.path())).await },
            )
        });
        proxy.lose_replies(true);
        ui.act(|app| {
            let input = StartThread {
                request_id: fresh_id(),
                project_id: None,
                location: Location::Local,
                agent: Some("fake".into()),
                account_id: None,
                model: None,
                effort: None,
                access: Access::None,
                prompt: "hello".into(),
                attachment_ids: vec![],
            };
            app.send(
                THREAD_START,
                input,
                None,
                "Start “hello”",
                |_, _: Result<Receipt, _>| {},
            );
        });
        ui.until("the lost reply", |app| app.unresolved.len() == 1);
        ui.snap("unconfirmed");
        proxy.lose_replies(false);
        ui.press("button", "Retry same request");
        ui.until("the original receipt", |app| app.unresolved.is_empty());
        let list = ui.call("thread.list", serde_json::json!({"includeArchived": true}));
        assert_eq!(list["threads"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn the_panel_never_crowds_out_the_conversation() {
        let mut ui = Ui::start();
        let made = ui.call(
            "thread.start",
            serde_json::json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello"}),
        );
        let id = made["threadId"].as_str().unwrap().to_owned();
        ui.act(|app| {
            app.open_thread(id);
            app.inspector = app.inspector.with_width(900.0);
            app.show_pane(crate::Pane::Files);
        });
        ui.until_shown("textbox", "Message");
        ui.until_shown("radio", "Files");
        for (width, height) in [(1240.0, 800.0), (900.0, 600.0), (760.0, 480.0)] {
            ui.resize(width, height);
            for _ in 0..60 {
                ui.rt().frame(1.0 / 60.0);
            }
            let field = ui.rt().find_by_role("textbox", "Message").unwrap();
            let tabs = ui.rt().find_by_role("radio", "Files").unwrap();
            let ([x, _, w, _], [tabs, ..]) = (field.rect, tabs.rect);
            ui.snap(&format!("panel-{width}"));
            assert!(w >= 200.0, "{w} points left to write in at {width}");
            assert!(x + w <= tabs, "the panel covers the message at {width}");
            ui.audit();
        }
        // In the smallest window each side makes way for the other.
        assert!(!ui.shows("textbox", "Search conversations"));
        ui.press("button", "Show sidebar");
        assert!(ui.shows("textbox", "Search conversations"));
        assert!(!ui.app().inspector.is_open());
        ui.press("button", "Show panel");
        assert!(ui.shows("radio", "Files") && !ui.shows("textbox", "Search conversations"));
        // A larger window brings back both, at the widths chosen for it.
        ui.resize(1600.0, 800.0);
        assert!(ui.shows("textbox", "Search conversations") && ui.shows("radio", "Files"));
        assert_eq!(ui.app().panel_width(), 900.0);
    }

    #[test]
    fn a_lost_server_marks_the_window_stale() {
        let mut ui = Ui::start();
        ui.server.stop();
        ui.until("the stream to drop", |app| {
            !app.live && app.stream_failure.is_some()
        });
        assert!(ui.tree().contains("Reconnecting"));
        ui.audit();
        ui.snap("stale");
    }

    /// The banner says it once, wherever there's still something to show.
    #[test]
    fn pages_dont_repeat_that_the_server_is_gone() {
        let mut ui = Ui::start();
        let project = ui.project("shop");
        let made = ui.call(
            "thread.start",
            serde_json::json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello", "projectId": project}),
        );
        let id = made["threadId"].as_str().unwrap().to_owned();
        ui.act(move |app| app.open_thread(id));
        ui.until_shown("textbox", "Message");
        let wait = |ui: &mut Ui| {
            for _ in 0..40 {
                ui.settle();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let mut repeated = vec![];
        for gone in [false, true] {
            if gone {
                ui.server.stop();
                ui.until("the stream to drop", |app| {
                    !app.live && app.stream_failure.is_some()
                });
            }
            for (pane, name) in crate::Pane::ALL {
                // Agents are read only while their panel is open, so later it
                // has nothing else to say.
                if gone && pane == crate::Pane::Agents {
                    continue;
                }
                ui.act(move |app| app.show_pane(pane));
                ui.act(|app| app.refresh(&crate::Hint::Everything));
                wait(&mut ui);
                if gone && ui.tree().contains("reachable") {
                    repeated.push(name);
                }
            }
        }
        assert!(repeated.is_empty(), "{repeated:?}");
        let mut ui = Ui::start();
        ui.project("shop");
        for gone in [false, true] {
            if gone {
                ui.server.stop();
                ui.until("the stream to drop", |app| {
                    !app.live && app.stream_failure.is_some()
                });
            }
            for (section, name) in crate::Section::ALL {
                ui.act(move |app| app.go(crate::Route::Settings(section)));
                ui.act(|app| app.refresh(&crate::Hint::Everything));
                wait(&mut ui);
                if gone && ui.tree().contains("reachable") {
                    repeated.push(name);
                }
            }
        }
        assert!(repeated.is_empty(), "{repeated:?}");
    }

    fn question(app: &mut crate::App, title: &str, body: &str) {
        app.ask(Confirm {
            title: title.into(),
            body: body.into(),
            action: "Do it".into(),
            danger: false,
            run: Box::new(|_| {}),
        });
    }

    #[test]
    fn a_long_title_leaves_room_for_the_words_and_buttons() {
        let mut ui = Ui::start();
        ui.resize(760.0, 480.0);
        let words = "Agents can read and change every file here. ".repeat(40);
        ui.act(move |app| question(app, &"long name ".repeat(26), &words));
        ui.pause();
        ui.snap("confirm-long-title");
        let all = ui.rt().elements();
        let at = |end: &str| all.iter().find(|e| e.path.ends_with(end)).unwrap().rect;
        let (words, button) = (at("confirm-words"), at("confirm-action"));
        let note = at("more-below");
        assert!(words[3] > 60.0, "{words:?}");
        assert!(note[1] >= words[1] + words[3], "{words:?} {note:?}");
        // The buttons have a line and some space above them.
        assert!(note[1] + note[3] + 16.0 <= button[1], "{note:?} {button:?}");
        assert!(button[1] + button[3] <= 480.0, "{button:?}");
    }

    #[test]
    fn a_question_that_comes_to_fit_no_longer_says_it_is_long() {
        let mut ui = Ui::start();
        ui.resize(760.0, 480.0);
        let words = "Agents can read and change every file here. ".repeat(20);
        ui.act(move |app| question(app, "Long?", &words));
        ui.pause();
        assert!(ui.tab_reaches("Long?"));
        assert!(ui.tree().contains("This is long"));
        ui.resize(1240.0, 1200.0);
        ui.pause();
        // Focus stays where it is until it moves on.
        assert_eq!(ui.focused(), "Long?");
        assert!(!ui.tree().contains("This is long"));
        ui.key(rune::Key::Tab);
        ui.pause();
        assert_eq!(ui.focused(), "Cancel");
        assert!(!ui.shows("group", "Long?"));
    }

    #[test]
    fn small_words_are_readable_on_every_badge() {
        use rune_kit::over;
        let ratio = |a: rune::Color, b: rune::Color| {
            let (a, b) = (a.luminance() + 0.05, b.luminance() + 0.05);
            a.max(b) / a.min(b)
        };
        let mut faint = vec![];
        for dark in [false, true] {
            let c = super::kit(dark).c;
            for page in [c.bg_base, c.layer_01] {
                // The chosen row of a list has badges too.
                let chosen = over(c.pressed, page);
                for (name, ink, fill) in [
                    ("quiet", c.text_muted, over(c.layer_02, chosen)),
                    ("key", c.text_muted, over(c.layer_03, page)),
                    ("accent", c.text_contrast, over(c.bg_accent, chosen)),
                    ("success", c.success.fg, over(c.success.bg, chosen)),
                    ("warning", c.warning.fg, over(c.warning.bg, chosen)),
                    ("danger", c.danger.fg, over(c.danger.bg, page)),
                    ("file", c.danger.fg, over(c.layer_02, page)),
                ] {
                    let ratio = ratio(ink, fill);
                    if ratio < 4.5 {
                        faint.push(format!("{dark} {name} {ratio:.2}"));
                    }
                }
            }
        }
        assert!(faint.is_empty(), "{faint:#?}");
    }
}
