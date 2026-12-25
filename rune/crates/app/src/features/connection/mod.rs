//! Setup, connection, access and the API inspector.

mod connect;
mod helper;
mod inspector;
mod parts;
mod problem;
mod saved;
mod server;
mod setup;
#[cfg(test)]
mod tests;
mod tokens;

#[cfg(test)]
pub use connect::followed;
pub use connect::{enter, moved, reconnect};
pub use parts::stuck;

use crate::{App, Hint, Route, Section, ui};
use lil_rune_core::Prepared;
use rune::{Cx, El, col, row};
use rune_kit::{Kit, SegmentedControl};
use serde_json::Value;

/// The client whose new token is on screen.
#[cfg(test)]
pub fn shown_client(app: &App) -> Option<String> {
    app.features.connection.tokens.shown_client()
}

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "server.hello",
    "api.list",
    "api.describe",
    "client.current",
    "client.issue",
    "client.revoke",
    "events",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Server,
    Tokens,
    Methods,
    Activity,
}

impl Tab {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Server, "Server"),
        (Self::Tokens, "Tokens"),
        (Self::Methods, "API"),
        (Self::Activity, "Activity"),
    ];
}

#[derive(Default)]
pub struct State {
    /// Survives a disconnect, unlike everything below.
    setup: connect::Setup,
    saved: saved::Saved,
    writer: saved::Writer,
    /// Changes to the saved token, and how many are still running.
    keychain: saved::Writer,
    keeping: usize,

    tab: Tab,
    server: server::Seen,
    tokens: tokens::Tokens,
    inspector: inspector::Inspector,
}

impl State {
    pub fn settled(&mut self) {
        self.tokens.settled();
    }

    /// Drop everything loaded from a server.
    pub fn forget(&mut self) {
        self.server = server::Seen::default();
        self.tokens.forget();
        self.inspector = inspector::Inspector::default();
    }

    /// Drop what was chosen for the last server too.
    pub fn leave(&mut self) {
        self.forget();
        self.tab = Tab::default();
        self.tokens = tokens::Tokens::default();
    }
}

/// Something the server only gets when it starts.
#[derive(Clone, Copy, Debug)]
pub enum Missing<'a> {
    /// The program for an agent, by its server name.
    Agent(&'a str),
    AnyAgent,
    Network,
}

/// How to start the server with what it's missing.
pub fn how_to_add(app: &App, missing: Missing) -> String {
    let named = |agent| crate::features::accounts::agent_name(agent).to_owned();
    if app.features.connection.saved.way == Some(saved::Way::Mac) {
        let network = "turn on “Let agents use the network”";
        let change = match missing {
            Missing::Agent(agent) => format!("choose the program for {}, {network}", named(agent)),
            Missing::AnyAgent => format!("choose the agent’s program, {network}"),
            Missing::Network => network.into(),
        };
        return format!(
            "Stop the server in Settings, under Connection. Then open Server options, {change} and start it again."
        );
    }
    let network = "--provider-network";
    let flags = match missing {
        Missing::Agent(agent @ ("codex" | "claude" | "opencode" | "gemini" | "antigravity")) => {
            format!("--{agent}, the full path to its program, and {network}")
        }
        Missing::Agent(_) | Missing::AnyAgent => {
            format!("the option for the agent’s program and {network}")
        }
        Missing::Network => network.into(),
    };
    format!("Start the server again with {flags}.")
}

/// The program the server on this computer was asked to use for an agent.
pub fn program(app: &App, agent: &str) -> Option<String> {
    let saved = &app.features.connection.saved;
    let path = match agent {
        _ if saved.way != Some(saved::Way::Mac) || saved.any_options => None,
        "codex" => saved.launch.codex.as_ref(),
        "claude" => saved.launch.claude.as_ref(),
        _ => None,
    };
    path.map(|path| path.to_string_lossy().into_owned())
}

fn visible(app: &App) -> bool {
    app.api.is_some() && app.route == Route::Settings(Section::Connection)
}

/// The request whose token is on screen.
pub fn shown(app: &App) -> Option<&String> {
    app.features.connection.tokens.shown()
}

/// Whether a new token could be shown right now.
pub fn shows_tokens(app: &App) -> bool {
    visible(app) && app.features.connection.tokens.can_show()
}

/// The server did this after all. Its first answer was lost.
pub fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    tokens::resumed(app, item, value);
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    if *hint == Hint::Everything {
        server::refreshed(app);
    }
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    if visible(app) {
        server::load(app);
    }
}

/// Put a token where [`launch`] looks for the one it saved.
pub fn give(secrets: &dyn lil_rune_core::SecretStore, url: &str, token: &str) {
    let entry = zeroize::Zeroizing::new(format!("{url}\n{token}"));
    if secrets.save(saved::TOKEN, entry.as_bytes()).is_err() {
        eprintln!("Can’t keep the token.");
    }
}

/// The window opened. Reconnect the way the person left it.
pub fn launch(app: &mut App) {
    connect::launch(app);
}

/// Shown until a server is verified.
pub fn setup(app: &App, k: &Kit, cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    setup::view(app, k, cx)
}

/// Settings › Connection.
pub fn section(app: &App, k: &Kit, _cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let Some(api) = &app.api else {
        return ui::empty(k, "Not connected", "Connect to a server first.");
    };
    let state = &app.features.connection;
    let selected = Tab::ALL.iter().position(|(tab, _)| *tab == state.tab);
    let tabs = SegmentedControl::new(&Tab::ALL.map(|(_, name)| name), selected)
        .label("Connection")
        .width(None)
        .on_pick(|app: &mut App, index: usize, _: &mut rune::Tx| {
            app.features.connection.tab = Tab::ALL[index].0;
        })
        .build(k)
        .key("connection-tabs");
    let body = match state.tab {
        Tab::Server => server::view(app, api, k),
        Tab::Tokens => tokens::view(app, api, k, layer),
        Tab::Methods => inspector::methods(app, api, k),
        Tab::Activity => inspector::activity(api, k),
    };
    tokens::reveal(app, k, layer);
    col()
        .key("connection")
        .w_full()
        .gap(20.0)
        .child(row().w_full().max_w(420.0).child(tabs.w_full()))
        .child(body)
}

#[cfg(test)]
pub fn tokens_chosen(app: &App) -> bool {
    app.features.connection.tokens.chose()
}
