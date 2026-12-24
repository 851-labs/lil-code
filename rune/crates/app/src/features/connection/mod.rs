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

pub use connect::reconnect;

use crate::{App, Hint, Route, Section, ui};
use rune::{Cx, El, col};
use rune_kit::{Kit, SegmentedControl, SegmentedMetrics};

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
        (Self::Tokens, "Client tokens"),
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

    tab: Tab,
    server: server::Seen,
    tokens: tokens::Tokens,
    inspector: inspector::Inspector,
}

impl State {
    /// Drop everything loaded from a server.
    pub fn forget(&mut self) {
        self.tab = Tab::default();
        self.server = server::Seen::default();
        self.tokens = tokens::Tokens::default();
        self.inspector = inspector::Inspector::default();
    }
}

fn visible(app: &App) -> bool {
    app.api.is_some() && app.route == Route::Settings(Section::Connection)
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
    // All four must fit beside the settings list in the smallest window.
    let mut tight = k.clone();
    tight.metrics.segmented = Some(SegmentedMetrics {
        padding_x: 7.0,
        ..SegmentedMetrics::kit(k)
    });
    let tabs = SegmentedControl::new(&Tab::ALL.map(|(_, name)| name), selected)
        .label("Connection")
        .fit()
        .on_pick(|app: &mut App, index: usize, _: &mut rune::Tx| {
            app.features.connection.tab = Tab::ALL[index].0;
        })
        .build(&tight)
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
        .child(rune::row().w_full().child(tabs))
        .child(body)
}
