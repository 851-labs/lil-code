//! One directory per feature. Each owns its methods, state, views and tests.

use crate::{App, Hint};
use lil_rune_core::Failure;

pub mod accounts;
pub mod changes;
pub mod composer;
pub mod connection;
pub mod devices;
pub mod files;
pub mod sidebar;
pub mod terminal;
pub mod tools;
pub mod transcript;
pub mod work;

pub struct Feature {
    pub name: &'static str,
    /// The API methods this feature is responsible for.
    pub methods: &'static [&'static str],
    pub refresh: fn(&mut App, &Hint),
    pub opened: fn(&mut App),
    /// What the person typed that only this window holds, as noun phrases
    /// such as “unsaved edits to main.rs” or “a commit message”.
    pub unsaved: fn(&App) -> Vec<String>,
}

pub const FEATURES: &[Feature] = &[
    Feature {
        name: "connection",
        methods: connection::METHODS,
        refresh: connection::refresh,
        opened: connection::opened,
        unsaved: |_| vec![],
    },
    Feature {
        name: "sidebar",
        methods: sidebar::METHODS,
        refresh: sidebar::refresh,
        opened: sidebar::opened,
        unsaved: sidebar::unsaved,
    },
    Feature {
        name: "transcript",
        methods: transcript::METHODS,
        refresh: transcript::refresh,
        opened: transcript::opened,
        unsaved: transcript::unsaved,
    },
    Feature {
        name: "composer",
        methods: composer::METHODS,
        refresh: composer::refresh,
        opened: composer::opened,
        unsaved: composer::unsaved,
    },
    Feature {
        name: "changes",
        methods: changes::METHODS,
        refresh: changes::refresh,
        opened: changes::opened,
        unsaved: changes::unsaved,
    },
    Feature {
        name: "files",
        methods: files::METHODS,
        refresh: files::refresh,
        opened: files::opened,
        unsaved: files::unsaved,
    },
    Feature {
        name: "terminal",
        methods: terminal::METHODS,
        refresh: terminal::refresh,
        opened: terminal::opened,
        unsaved: |_| vec![],
    },
    Feature {
        name: "accounts",
        methods: accounts::METHODS,
        refresh: accounts::refresh,
        opened: accounts::opened,
        unsaved: |_| vec![],
    },
    Feature {
        name: "devices",
        methods: devices::METHODS,
        refresh: devices::refresh,
        opened: devices::opened,
        unsaved: |_| vec![],
    },
    Feature {
        name: "work",
        methods: work::METHODS,
        refresh: work::refresh,
        opened: work::opened,
        unsaved: work::unsaved,
    },
    Feature {
        name: "tools",
        methods: tools::METHODS,
        refresh: tools::refresh,
        opened: tools::opened,
        unsaved: |_| vec![],
    },
];

#[derive(Default)]
pub struct States {
    pub connection: connection::State,
    pub sidebar: sidebar::State,
    pub transcript: transcript::State,
    pub composer: composer::State,
    pub changes: changes::State,
    pub files: files::State,
    pub terminal: terminal::State,
    pub accounts: accounts::State,
    pub devices: devices::State,
    pub work: work::State,
    pub tools: tools::State,
}

/// Everything typed that would be lost by quitting or connecting to another
/// server, ready for a sentence. `None` when there's nothing.
pub fn unsaved(app: &App) -> Option<String> {
    let mut all: Vec<_> = FEATURES.iter().flat_map(|f| (f.unsaved)(app)).collect();
    let last = all.pop()?;
    Some(if all.is_empty() {
        last
    } else {
        format!("{} and {last}", all.join(", "))
    })
}

/// An unclear outcome is known now, so stop saying it isn't.
fn clear(failure: &mut Option<Failure>) {
    failure.take_if(|failure| failure.uncertain());
}

/// The part of the window that says how a command like this ended.
pub fn area(method: &str) -> &str {
    if method.starts_with("remote.login") {
        return "accounts";
    }
    match method.split('.').next().unwrap_or_default() {
        "account" | "preferences" => "accounts",
        "device" | "session" => "devices",
        "project" | "section" | "sidebar" | "thread" => "sidebar",
        "queue" | "remote" => "composer",
        other => other,
    }
}

impl States {
    /// What became of a command like this was found out. Its page may still
    /// say that it wasn't confirmed, next to the button that repeats it.
    pub fn settled(&mut self, method: &str) {
        match area(method) {
            "accounts" => self.accounts.settled(),
            "devices" => self.devices.settled(),
            "extension" => self.tools.extensions.settled(),
            "mcp" => self.tools.mcp.settled(method),
            "sidebar" => self.sidebar.settled(),
            "composer" => self.composer.settled(),
            "subagent" => self.work.agents.settled(),
            "task" => self.work.tasks.settled(),
            "client" => self.connection.settled(),
            _ => {}
        }
    }

    /// A different server. What was typed for the last one doesn't follow.
    pub fn leave(&mut self) {
        self.connection.leave();
        self.accounts.leave();
        self.devices.leave();
        self.tools.leave();
        self.sidebar.leave();
        self.transcript.leave();
        self.composer.leave();
        self.changes.leave();
        self.files.leave();
        self.work.leave();
    }

    /// Access ended, or the person left. What's kept in case the connection
    /// comes back by itself goes too, when it lets someone in.
    pub fn hide(&mut self) {
        self.accounts.hide();
        self.devices.hide();
    }

    /// Drop everything loaded from the server. What the person typed stays,
    /// in case they come back to the same one.
    pub fn forget(&mut self) {
        self.connection.forget();
        self.sidebar.forget();
        self.transcript.forget();
        self.composer.forget();
        self.changes.forget();
        self.files.forget();
        self.terminal.forget();
        self.accounts.forget();
        self.devices.forget();
        self.work.forget();
        self.tools.forget();
    }
}

/// The connection ends. Say what that leaves open and won't be listed.
pub fn ending(app: &mut App) {
    accounts::ending(app);
    tools::ending(app);
    terminal::ending(app);
}
