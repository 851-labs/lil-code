//! Drive the real window against a real server, without a screen.
//! Set `LIL_RUNE_SNAP=<dir>` to also write PNGs from [`Ui::snap`].

use crate::{App, shell};
use lil_rune_core::{Api, MemorySecrets, testing::Server};
use rune::{Env, Runtime};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const SIZE: (f32, f32) = (1240.0, 800.0);

enum Driver {
    Plain(Box<Runtime<App>>),
    Drawn(Box<rune::tooling::headless::HeadlessStepper<App>>, PathBuf),
}

pub struct Ui {
    driver: Driver,
    pub server: Server,
    pub tokio: tokio::runtime::Runtime,
}

impl Ui {
    /// A window connected with the owner token, with its lists loaded.
    pub fn start() -> Self {
        Self::with(Server::start(), |server| Box::pin(server.owner()))
    }

    /// Connect some other way, for example `Box::pin(server.scoped(..))`.
    pub fn with(
        server: Server,
        connect: impl for<'a> FnOnce(
            &'a Server,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<Arc<Api>, lil_rune_core::Failure>> + 'a>,
        >,
    ) -> Self {
        let mut ui = Self::unconnected(server);
        let api = ui.tokio.block_on(connect(&ui.server));
        let api = api.unwrap_or_else(|failure| panic!("connect: {failure:?}"));
        ui.act(move |app| app.connected(api));
        ui.until("the refresh stream", |app| app.live);
        ui
    }

    /// The setup screen, before any server.
    pub fn unconnected(server: Server) -> Self {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let data = server.dir.path().join("app");
        let app = App::with_handle(
            tokio.handle().clone(),
            data,
            Arc::new(MemorySecrets::default()),
        );
        let driver = match std::env::var_os("LIL_RUNE_SNAP") {
            Some(dir) => {
                let config = rune::tooling::headless::HeadlessStepperConfig::default()
                    .size(SIZE.0, SIZE.1)
                    .scale(2.0)
                    .dark(std::env::var_os("LIL_RUNE_LIGHT").is_none());
                let spec = rune::AppSpec {
                    setup: None,
                    ..shell::spec()
                };
                let app = rune::App::new_with(spec, move || app);
                Driver::Drawn(Box::new(app.headless_stepper(config).unwrap()), dir.into())
            }
            None => {
                let mut rt = Runtime::new(app, shell::view, SIZE, Env::new(true, 2.0));
                // The window's own shortcuts, as in the real app.
                rt.on_key = shell::spec().on_key;
                Driver::Plain(Box::new(rt))
            }
        };
        let mut ui = Self {
            driver,
            server,
            tokio,
        };
        ui.settle();
        ui
    }

    pub fn rt(&mut self) -> &mut Runtime<App> {
        match &mut self.driver {
            Driver::Plain(rt) => rt,
            Driver::Drawn(stepper, _) => stepper.runtime_mut(),
        }
    }

    pub fn app(&mut self) -> &App {
        &self.rt().state
    }

    /// Resize the window, as dragging its corner would.
    pub fn resize(&mut self, width: f32, height: f32) {
        match &mut self.driver {
            Driver::Plain(rt) => rt.set_viewport((width, height), 2.0),
            Driver::Drawn(stepper, _) => stepper.resize((width, height), 2.0).unwrap(),
        }
        self.settle();
    }

    /// Change state directly, for arranging a test. Prefer pressing controls.
    pub fn act(&mut self, change: impl FnOnce(&mut App)) {
        self.rt().update(|app, _| change(app));
        self.settle();
    }

    /// Deliver finished work and lay out a few frames.
    pub fn settle(&mut self) {
        self.rt().update(|app, tx| {
            app.poll();
            crate::shell::pass_on(app, tx);
        });
        for _ in 0..3 {
            self.rt().frame(1.0 / 60.0);
        }
    }

    /// Stop following the server and let every running request finish, so
    /// state arranged with [`Ui::act`] isn't replaced by a late answer.
    #[track_caller]
    pub fn hold(&mut self) {
        let start = Instant::now();
        self.rt().update(|app, _| {
            if let Some(stream) = app.stream.take() {
                stream.abort();
            }
        });
        loop {
            // Ask before polling: a finished task has already posted its job.
            let idle = self.app().link.running() == 0;
            let mut changed = false;
            self.rt().update(|app, _| changed = app.poll());
            self.rt().frame(1.0 / 60.0);
            if idle && !changed && self.app().link.running() == 0 {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "requests are still running"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// What a wait that took too long saw: the connection, its last calls and
    /// the window.
    fn stuck(&mut self) -> String {
        let app = self.app();
        let calls = app.api.as_ref().map(|api| api.log()).unwrap_or_default();
        let last: Vec<_> = (calls.iter().rev().take(16).rev())
            .map(|call| format!("{} {:?} {:?}", call.method, call.took, call.failure))
            .collect();
        let state = format!(
            "live {}, {:?}, {} unconfirmed",
            app.live,
            app.stream_failure,
            app.unresolved.len(),
        );
        format!("{state}\n{}\n{}", last.join("\n"), self.tree())
    }

    /// Click where nothing is.
    #[track_caller]
    pub fn let_go(&mut self) {
        let all = self.rt().elements();
        let empty = all.iter().find(|e| e.key.as_deref() == Some("main"));
        let empty = empty.unwrap().rect;
        let (x, y) = (empty[0] + 4.0, empty[1] + empty[3] / 3.0);
        self.rt().pointer_move(x, y);
        self.rt().pointer_down(x, y);
        self.rt().pointer_up(x, y);
        self.settle();
        assert_eq!(self.focused(), "");
    }

    /// Wait for state, or fail after ten seconds showing the window's text.
    #[track_caller]
    pub fn until(&mut self, what: &str, ready: impl Fn(&App) -> bool) {
        let start = Instant::now();
        loop {
            self.settle();
            if ready(self.app()) {
                return;
            }
            if start.elapsed() > Duration::from_secs(10) {
                panic!("timed out waiting for {what}\n{}", self.stuck());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Wait for a control or text to appear.
    #[track_caller]
    pub fn until_shown(&mut self, role: &str, name: &str) {
        let start = Instant::now();
        while !self.shows(role, name) {
            if start.elapsed() > Duration::from_secs(10) {
                panic!("timed out waiting for {role} “{name}”\n{}", self.stuck());
            }
            std::thread::sleep(Duration::from_millis(10));
            self.settle();
        }
    }

    /// The same, until it can be used. A disabled control ignores a press
    /// without a word.
    #[track_caller]
    fn until_ready(&mut self, role: &str, name: &str) {
        self.until_shown(role, name);
        let start = Instant::now();
        while self.disabled(role, name) {
            if start.elapsed() > Duration::from_secs(10) {
                panic!("{role} “{name}” stays disabled\n{}", self.tree());
            }
            std::thread::sleep(Duration::from_millis(10));
            self.settle();
        }
    }

    /// Wait for words anywhere on screen.
    #[track_caller]
    pub fn until_says(&mut self, words: &str) {
        let start = Instant::now();
        while !self.tree().contains(words) {
            if start.elapsed() > Duration::from_secs(10) {
                panic!("timed out waiting for “{words}”\n{}", self.stuck());
            }
            std::thread::sleep(Duration::from_millis(10));
            self.settle();
        }
    }

    pub fn shows(&mut self, role: &str, name: &str) -> bool {
        !self.rt().find_all_by_role(role, name).is_empty()
    }

    /// Press a control by its accessible role and name, scrolling to it first.
    #[track_caller]
    pub fn press(&mut self, role: &str, name: &str) {
        self.until_ready(role, name);
        // Something that loads meanwhile can push it away again, so go on
        // until scrolling no longer moves it.
        for _ in 0..10 {
            // A smooth scroll takes a few frames.
            self.scroll_to(role, name, 40);
            let place = self.places(role, name);
            self.scroll_to(role, name, 3);
            if self.places(role, name) == place {
                break;
            }
        }
        assert!(
            self.shows(role, name),
            "{role} “{name}” went\n{}",
            self.stuck()
        );
        self.rt().click_by_role(role, name);
        self.settle();
    }

    /// Click a control that must be disabled, to show that nothing comes of it.
    #[track_caller]
    pub fn refuse(&mut self, role: &str, name: &str) {
        self.until_shown(role, name);
        assert!(self.disabled(role, name), "{role} “{name}” isn’t disabled");
        self.scroll_to(role, name, 40);
        self.rt().click_by_role(role, name);
        self.settle();
    }

    fn scroll_to(&mut self, role: &str, name: &str, frames: usize) {
        let scroll = rune::a11y::Action::ScrollIntoView;
        self.rt()
            .accessibility_action_by_role(role, name, scroll, None)
            .ok();
        for _ in 0..frames {
            self.rt().frame(1.0 / 60.0);
        }
    }

    /// Where the matching controls are drawn.
    fn places(&mut self, role: &str, name: &str) -> Vec<[f32; 4]> {
        let found = self.rt().find_all_by_role(role, name);
        found.iter().map(|control| control.rect).collect()
    }

    /// Whether every matching control is disabled.
    pub fn disabled(&mut self, role: &str, name: &str) -> bool {
        let found = self.rt().find_all_by_role(role, name);
        found.iter().all(|control| control.disabled)
    }

    /// Focus a text field by name and paste into it.
    #[track_caller]
    pub fn fill(&mut self, name: &str, words: &str) {
        self.until_shown("textbox", name);
        self.rt().focus_by_role("textbox", name);
        self.settle();
        self.rt().paste(words);
        self.settle();
    }

    /// The accessibility tree as JSON text. Good for `contains` checks.
    pub fn tree(&mut self) -> String {
        self.rt().accessibility_json().to_string()
    }

    /// Whether the app itself sent this method successfully.
    pub fn sent(&mut self, method: &str) -> bool {
        self.app().api.as_ref().is_some_and(|api| {
            api.log()
                .iter()
                .any(|call| call.method == method && call.failure.is_none())
        })
    }

    /// Pair this window's server with another real one that has a project
    /// called `name`. Returns the other device's ID and the project's.
    pub fn pair(&mut self, other: &Server, name: &str) -> (String, String) {
        let project = self.tokio.block_on(other.project(name));
        let ask = |method, input| self.tokio.block_on(other.call(method, input));
        let invite = ask("device.invite", serde_json::json!({"requestId": "invite"}));
        let device = ask("device.list", serde_json::json!({}))["deviceId"].clone();
        self.call(
            "device.join",
            serde_json::json!({"requestId": "join", "code": invite["code"]}),
        );
        let start = Instant::now();
        while !self
            .call("project.list", serde_json::json!({}))
            .to_string()
            .contains(&project)
        {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the servers never synced"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        (device.as_str().unwrap().to_owned(), project)
    }

    /// Fail when a control has no name, is too small or can't take focus.
    #[track_caller]
    pub fn audit(&mut self) {
        let issues = self.rt().a11y_audit();
        assert!(issues.is_empty(), "accessibility: {issues:#?}");
        self.audit_live();
    }

    /// Fail when something that speaks as it appears has no name. The Mac says
    /// only the name.
    #[track_caller]
    pub fn audit_live(&mut self) {
        let update = self.rt().accessibility_tree();
        for (_, node) in &update.nodes {
            let live = (node.live()).is_some_and(|live| format!("{live:?}") != "Off");
            // Rune's own line for announcements waits empty.
            let waits = node.bounds().is_none_or(|place| place.width() <= 1.0);
            // Plain text is its own name.
            let text = format!("{:?}", node.role()) == "Label";
            let name = if text { node.value() } else { node.label() };
            let named = name.is_some_and(|name| !name.is_empty());
            assert!(!live || waits || named, "never said: {node:?}");
        }
    }

    /// The name of what has keyboard focus.
    pub fn focused(&mut self) -> String {
        // The window itself stands in when no control has focus.
        if !self.rt().has_focus() {
            return String::new();
        }
        let update = self.rt().accessibility_tree();
        let mut nodes = update.nodes.iter();
        let node = nodes.find(|(id, _)| *id == update.focus);
        node.and_then(|(_, node)| node.label())
            .unwrap_or_default()
            .into()
    }

    /// Focus a control as Tab would, then press Space.
    #[track_caller]
    pub fn space(&mut self, role: &str, name: &str) {
        self.until_ready(role, name);
        self.rt().focus_by_role(role, name);
        self.settle();
        let space = || rune::KeyEvent {
            key: rune::Key::Text(" ".into()),
            mods: rune::Mods::default(),
        };
        self.rt().key(space());
        self.rt().frame(1.0 / 60.0);
        self.rt().key_up(space());
        self.settle();
    }

    /// Wait for keyboard focus to reach a control. Some work finishes first.
    #[track_caller]
    pub fn until_focused(&mut self, name: &str) {
        let start = Instant::now();
        loop {
            let now = self.focused();
            if now == name {
                return;
            }
            let late = start.elapsed() > Duration::from_secs(10);
            assert!(!late, "focus is on “{now}”, not “{name}”");
            std::thread::sleep(Duration::from_millis(10));
            self.settle();
        }
    }

    /// Wait until something has keyboard focus, and say what. It's handed over
    /// a moment after the pressed control went away.
    #[track_caller]
    pub fn until_any_focus(&mut self) -> String {
        let start = Instant::now();
        while self.focused().is_empty() {
            let late = start.elapsed() > Duration::from_secs(10);
            assert!(!late, "nothing has focus");
            std::thread::sleep(Duration::from_millis(10));
            self.settle();
        }
        self.focused()
    }

    /// Press a key once.
    pub fn key(&mut self, key: rune::Key) {
        let event = || rune::KeyEvent {
            key: key.clone(),
            mods: rune::Mods::default(),
        };
        self.rt().key(event());
        self.rt().frame(1.0 / 60.0);
        self.rt().key_up(event());
        self.settle();
    }

    /// Press this with a real pointer, which also moves focus as a click does.
    #[track_caller]
    pub fn click(&mut self, role: &str, name: &str) {
        self.until_shown(role, name);
        self.pause();
        let [x, y, w, h] = self.rt().find_all_by_role(role, name)[0].rect;
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        self.rt().pointer_move(x, y);
        self.settle();
        self.rt().pointer_down(x, y);
        self.rt().pointer_up(x, y);
        self.settle();
    }

    /// Let motion finish.
    pub fn pause(&mut self) {
        for _ in 0..60 {
            self.rt().frame(1.0 / 60.0);
        }
    }

    /// How far down the scrolling element at the end of this path is.
    #[track_caller]
    pub fn scrolled(&mut self, end: &str) -> f64 {
        self.pause();
        let all = self.rt().elements();
        let found = all.iter().find(|e| e.path.ends_with(end));
        let path = found.unwrap_or_else(|| panic!("no {end}")).path.clone();
        self.rt().scroll_offset_f64(&path).unwrap().1.abs()
    }

    /// Whether Tab reaches a control whose name has these words.
    pub fn tab_reaches(&mut self, words: &str) -> bool {
        (0..90).any(|_| {
            self.key(rune::Key::Tab);
            self.focused().contains(words)
        })
    }

    /// Connect to the same server again, as a restart or Reconnect does.
    pub fn reconnect(&mut self) {
        let dir = self.server.dir.path().to_owned();
        let (url, token) = (self.server.url.clone(), self.server.token.clone().into());
        let api = lil_rune_core::connect_direct(&url, token, None, Some(&dir));
        let api = self.tokio.block_on(api).unwrap();
        self.act(move |app| {
            crate::features::connection::enter(app, api);
        });
        self.until("the stream", |app| app.live);
    }

    /// The same, as finished work brings it, and while nothing is read yet.
    pub fn come_back(&mut self) {
        let api = self.tokio.block_on(self.server.owner()).unwrap();
        let link = self.app().link.clone();
        link.post(move |app| crate::features::connection::enter(app, api));
        self.settle();
    }

    /// The server moved, and the app followed it by itself.
    pub fn moved(&mut self) {
        let api = self.tokio.block_on(self.server.owner()).unwrap();
        let link = self.app().link.clone();
        link.post(move |app| crate::features::connection::followed(app, api));
        self.settle();
    }

    /// Type letter by letter.
    pub fn type_out(&mut self, words: &str) {
        for letter in words.chars() {
            self.key(rune::Key::Text(letter.to_string()));
        }
    }

    /// Tab through the whole window. Fails on a stop that isn't in sight.
    #[track_caller]
    pub fn tabs_in_sight(&mut self) {
        let mut hidden = vec![];
        for back in [false, true] {
            let mut first = None;
            for _ in 0..200 {
                let event = || rune::KeyEvent {
                    key: rune::Key::Tab,
                    mods: rune::Mods {
                        shift: back,
                        ..rune::Mods::default()
                    },
                };
                self.rt().key(event());
                self.rt().frame(1.0 / 60.0);
                self.rt().key_up(event());
                self.settle();
                for _ in 0..30 {
                    self.rt().frame(1.0 / 60.0);
                }
                let mut at = String::new();
                self.rt().update(|_, tx| {
                    at = tx.focused_path().unwrap_or_default().to_owned();
                });
                if first.as_ref() == Some(&at) {
                    break;
                }
                first.get_or_insert(at);
                let part = self.in_sight();
                if part < 0.9 {
                    hidden.push(format!(
                        "{} {:?}: {part}",
                        self.focused(),
                        (self.app().window.get(), back)
                    ));
                }
            }
        }
        assert!(hidden.is_empty(), "{hidden:#?}");
    }

    /// Wait until what has focus shows whole.
    #[track_caller]
    pub fn until_in_sight(&mut self) {
        let start = Instant::now();
        while self.in_sight() < 0.9 {
            let (name, part) = (self.focused(), self.in_sight());
            let waited = start.elapsed() > Duration::from_secs(5);
            assert!(!waited, "“{name}” shows {part}");
            self.settle();
            self.rt().frame(1.0 / 60.0);
        }
    }

    /// How much of what has focus shows, from none to all of its height.
    pub fn in_sight(&mut self) -> f64 {
        let tree: Value = serde_json::from_str(&self.tree()).unwrap();
        let window = tree["bounds"].clone();
        let mut clips = vec![serde_json::from_value(window).unwrap()];
        let Some([_, y, _, high]) = focus(&tree, &mut clips) else {
            return 0.0;
        };
        let top = clips.iter().fold(y, |top, clip| top.max(clip[1]));
        let end = clips
            .iter()
            .fold(y + high, |end, clip| end.min(clip[1] + clip[3]));
        (end - top).max(0.0) / high
    }

    /// What's read after the name of the control in focus.
    pub fn described(&mut self) -> String {
        let update = self.rt().accessibility_tree();
        let mut nodes = update.nodes.iter();
        let node = nodes.find(|(id, _)| *id == update.focus);
        node.and_then(|(_, node)| node.description())
            .unwrap_or_default()
            .into()
    }

    /// Press a button from the keyboard, then expect focus on this control.
    #[track_caller]
    pub fn leads(&mut self, name: &str, to: &str) {
        self.space("button", name);
        self.until_focused(to);
    }

    /// Two projects that share a name, as a checkout and its copy often do.
    pub fn twins(&self) {
        for folder in ["client", "archive"] {
            let path = self.server.repository(folder);
            let input = serde_json::json!({"requestId": lil_rune_core::fresh_id(), "path": path,
                "name": "api", "trusted": true});
            self.call("project.register", input);
        }
    }

    /// Expect every choice in the open menu to read differently from its name
    /// alone, and to say more in its description.
    #[track_caller]
    pub fn distinct(&mut self) {
        fn walk(node: &Value, names: &mut Vec<String>) {
            if node["role"]
                .as_str()
                .is_some_and(|role| role.contains("option"))
            {
                names.extend(node["name"].as_str().map(str::to_owned));
            }
            for child in node["children"].as_array().into_iter().flatten() {
                walk(child, names);
            }
        }
        let mut names = vec![];
        walk(&serde_json::from_str(&self.tree()).unwrap(), &mut names);
        let update = self.rt().accessibility_tree();
        let about = |name: &String| {
            let mut nodes = update.nodes.iter();
            let node =
                nodes.find(|(_, node)| node.label() == Some(name) && node.description().is_some());
            node.and_then(|(_, node)| node.description())
                .unwrap_or_default()
                .to_owned()
        };
        let all: Vec<_> = names.iter().map(|name| (name, about(name))).collect();
        let unlike: std::collections::HashSet<_> = names.iter().collect();
        assert!(all.len() > 1 && unlike.len() == all.len(), "{all:?}");
        assert!(all.iter().any(|(_, about)| !about.is_empty()), "{all:?}");
    }

    /// Expect a screen reader to hear this.
    #[track_caller]
    pub fn hears(&mut self, words: &str) {
        let mut heard = vec![];
        for _ in 0..500 {
            heard.extend(self.said());
            if heard.iter().any(|said| said.contains(words)) {
                return;
            }
            self.settle();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("“{words}” wasn’t said, only {heard:?}\n{}", self.stuck());
    }

    /// Everything said to a screen reader since the last call.
    pub fn said(&mut self) -> Vec<String> {
        let said = self.rt().take_announcements();
        said.into_iter().map(|(words, _)| words).collect()
    }

    /// Audit the screen, and write `<name>.png` when `LIL_RUNE_SNAP` is set.
    #[track_caller]
    pub fn snap(&mut self, name: &str) {
        for _ in 0..40 {
            self.rt().frame(1.0 / 60.0);
        }
        self.audit();
        let Driver::Drawn(stepper, dir) = &mut self.driver else {
            return;
        };
        let (frame, _) = stepper.step_and_read_rgba().unwrap();
        std::fs::create_dir_all(&*dir).unwrap();
        let png = rune::encode_png_rgba8(frame.width, frame.height, &frame.bytes).unwrap();
        std::fs::write(dir.join(format!("{name}.png")), png).unwrap();
    }

    /// Call the server directly as the owner, for arranging and checking.
    pub fn call(&self, method: &str, input: Value) -> Value {
        self.tokio.block_on(self.server.call(method, input))
    }

    /// Register a trusted Git project and wait for the app to list it.
    pub fn project(&self, name: &str) -> String {
        self.tokio.block_on(self.server.project(name))
    }
}

/// Where the control in focus is. Leaves the areas that cut it off in `clips`.
fn focus(node: &Value, clips: &mut Vec<[f64; 4]>) -> Option<[f64; 4]> {
    let at = || serde_json::from_value(node["bounds"].clone()).ok();
    let is = |name: &str| {
        let mut states = node["states"].as_array().into_iter().flatten();
        states.any(|state| state == name)
    };
    if is("focused") {
        return at();
    }
    let clip = is("clips") || node["key"] == "main";
    if clip {
        clips.push(at()?);
    }
    let mut children = node["children"].as_array().into_iter().flatten();
    let found = children.find_map(|child| focus(child, clips));
    if clip && found.is_none() {
        clips.pop();
    }
    found
}
