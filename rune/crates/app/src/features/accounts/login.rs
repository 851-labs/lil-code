//! Sign a paired Linux computer in to a subscription from here.
//!
//! The host runs the provider's own program and answers with a link to this
//! computer. That link works once and is a secret: it opens only on a press,
//! is never drawn, and is dropped as soon as sign-in stops waiting.

use super::{Entry, agent_name};
use crate::ui::{Marked as _, Says as _};
use crate::{
    App, Route, Section,
    app::{EMPTY, Outcome, now_ms},
    ui,
};
use lil_rune_core::{
    Failure, Gate, Prepared, fresh_id,
    model::Open,
    protocol::{
        AccountAuth, CancelLogin, Device, Devices, LoginId, LoginState, StartLogin,
        methods::{DEVICE_LIST, REMOTE_LOGIN_CANCEL, REMOTE_LOGIN_READ, REMOTE_LOGIN_START},
    },
};
use rune::{El, Tx, col, row, text};
use rune_kit::{
    Badge, BadgeVariant, ButtonVariant, Callout, Kit, Select, SelectAppearance, SelectOption,
    SelectState,
};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;
use zeroize::Zeroizing;

/// The server drops a sign-in after this long.
const LIFETIME_MS: u64 = 5 * 60 * 1000;
const POLL: Duration = Duration::from_secs(1);
const COPIED: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Login {
    gate: Gate,
    /// Nothing until the list is read.
    devices: Option<Vec<Device>>,
    devices_failure: Option<Failure>,
    host: Option<String>,
    account: Option<String>,
    host_picker: SelectState,
    account_picker: SelectState,
    starting: bool,
    failure: Option<Failure>,
    pub(super) session: Option<Session>,
}

impl Login {
    #[cfg(test)]
    pub fn devices_failed(&self) -> bool {
        self.devices_failure.is_some()
    }

    pub fn settled(&mut self) {
        crate::features::clear(&mut self.failure);
        if let Some(session) = &mut self.session {
            crate::features::clear(&mut session.trouble);
        }
    }

    /// Keep the sign-in, which goes on without this connection, but not its
    /// link. The next look brings that back. A start or cancel on its way is
    /// answered through [`resumed`], or listed as unconfirmed.
    pub fn forget(&mut self) {
        let mut session = self.session.take();
        if let Some(session) = &mut session {
            session.address = Address::None;
            session.away = true;
            session.cancelling = false;
        }
        *self = Self {
            host: self.host.take(),
            account: self.account.take(),
            session,
            ..Self::default()
        };
    }
}

/// One sign-in, kept in memory only.
pub(super) struct Session {
    /// The connection ended since the last look, so nothing is looking now.
    away: bool,
    /// Which run of looks may go on.
    looks: u64,
    login_id: String,
    owner_id: String,
    account_id: String,
    pub(super) state: Open<LoginState>,
    pub(super) address: Address,
    error: Option<String>,
    started: u64,
    /// Why the last look at it failed. Looking continues until it expires.
    trouble: Option<Failure>,
    cancelling: bool,
    /// Opening the browser failed, so offer the clipboard.
    stuck: bool,
}

#[derive(Default)]
pub(super) enum Address {
    #[default]
    None,
    Ready(Zeroizing<String>),
    /// Not the one shape this app opens.
    Unfamiliar,
}

impl Address {
    fn new(link: Option<Zeroizing<String>>) -> Self {
        match link {
            None => Self::None,
            Some(link) if local_launch(&link) => Self::Ready(link),
            Some(_) => Self::Unfamiliar,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    login_id: String,
    owner_id: String,
    account_id: String,
    state: Open<LoginState>,
    #[serde(default)]
    launch_url: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// The exact link the local server makes: `http://127.0.0.1:<port>/login/<id>`.
/// The same rule as the command line's, so nothing else is ever opened.
fn local_launch(url: &str) -> bool {
    let Some((port, id)) = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.split_once("/login/"))
    else {
        return false;
    };
    port.parse::<u16>()
        .is_ok_and(|number| number >= 1024 && number.to_string() == port)
        && canonical_id(id)
}

/// A UUID exactly as the server writes one: lowercase with hyphens.
fn canonical_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

impl Session {
    fn new(login_id: String, owner_id: String, account_id: String) -> Self {
        Self {
            away: false,
            looks: 0,
            login_id,
            owner_id,
            account_id,
            state: Open::Known(LoginState::Starting),
            address: Address::None,
            error: None,
            started: now_ms(),
            trouble: None,
            cancelling: false,
            stuck: false,
        }
    }

    fn pending(&self) -> bool {
        !matches!(
            self.state,
            Open::Known(
                LoginState::Connected
                    | LoginState::Cancelled
                    | LoginState::Expired
                    | LoginState::Failed
            )
        )
    }

    /// Stop here. The link is useless now, so it goes too.
    fn end(&mut self, state: LoginState) {
        self.state = Open::Known(state);
        self.address = Address::None;
        self.trouble = None;
        self.cancelling = false;
    }

    /// Take a fresh report, unless it's about something else.
    fn follow(&mut self, report: Report) {
        // Wrapped first, so it's wiped whatever happens next.
        let link = report.launch_url.map(Zeroizing::new);
        if report.login_id != self.login_id
            || report.owner_id != self.owner_id
            || report.account_id != self.account_id
        {
            self.end(LoginState::Failed);
            self.error = Some("mismatch".into());
            return;
        }
        self.trouble = None;
        self.error = report.error;
        let waiting = report.state.known() == Some(LoginState::Waiting);
        self.state = report.state;
        self.address = if waiting {
            Address::new(link)
        } else {
            Address::None
        };
    }
}

fn offered(app: &App) -> bool {
    app.api
        .as_ref()
        .is_some_and(|api| api.has_capability("remoteLogin"))
        && app.allows(REMOTE_LOGIN_START, None)
        && app.allows(DEVICE_LIST, None)
}

/// Paired computers, needed to choose where to sign in.
pub(super) fn load_devices(app: &mut App) {
    if !offered(app) {
        return;
    }
    let Some(ticket) = app.features.accounts.login.gate.begin() else {
        return;
    };
    app.read(
        DEVICE_LIST,
        EMPTY,
        None,
        move |app, result: Outcome<Devices>| {
            let login = &mut app.features.accounts.login;
            let Some(again) = login.gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(list) => {
                    login.devices_failure = None;
                    let paired = list
                        .devices
                        .into_iter()
                        .filter(|device| {
                            device.device_id != list.device_id
                                && !list.revoked.contains(&device.device_id)
                        })
                        .collect();
                    login.devices = Some(paired);
                }
                Err(failure) => login.devices_failure = Some(failure),
            }
            if again {
                load_devices(app);
            }
        },
    );
}

/// Subscription accounts whose agent has its own sign-in program.
fn eligible(app: &App) -> impl Iterator<Item = &Entry> {
    app.features.accounts.entries.iter().filter(|entry| {
        entry.is(AccountAuth::Subscription) && matches!(entry.agent.as_str(), "codex" | "claude")
    })
}

/// The chosen computer and account, or the only ones there are.
fn choice(app: &App) -> (Option<&Device>, Option<&Entry>) {
    let login = &app.features.accounts.login;
    let devices = login.devices.as_deref().unwrap_or_default();
    let device = match &login.host {
        Some(id) => devices.iter().find(|d| d.device_id == *id),
        None => (devices.len() == 1).then(|| devices.first()).flatten(),
    };
    let account = match &login.account {
        Some(id) => eligible(app).find(|a| a.account_id == *id),
        None => {
            let mut all = eligible(app);
            all.next().filter(|_| all.next().is_none())
        }
    };
    (device, account)
}

fn start(app: &mut App) {
    let (Some(device), Some(account)) = choice(app) else {
        return;
    };
    let (owner_id, account_id) = (device.device_id.clone(), account.account_id.clone());
    let label = format!(
        "Sign “{}” in on {}",
        ui::visible(&account.name),
        device.address
    );
    let login = &mut app.features.accounts.login;
    if login.starting || login.session.as_ref().is_some_and(Session::pending) {
        return;
    }
    login.starting = true;
    login.failure = None;
    login.session = None;
    let input = StartLogin {
        request_id: fresh_id(),
        owner_id: owner_id.clone(),
        account_id: account_id.clone(),
    };
    app.send(
        REMOTE_LOGIN_START,
        input,
        None,
        label,
        move |app, result: Outcome<LoginId>| {
            let login = &mut app.features.accounts.login;
            login.starting = false;
            match result {
                Ok(LoginId { login_id }) => follow(app, login_id, owner_id, account_id),
                Err(failure) => login.failure = Some(failure),
            }
        },
    );
}

fn follow(app: &mut App, login_id: String, owner_id: String, account_id: String) {
    let login = &mut app.features.accounts.login;
    login.failure = None;
    login.session = Some(Session::new(login_id.clone(), owner_id, account_id));
    if showing(app) {
        app.follow = Some(("login-cancel".into(), &["login-actions"]));
    }
    look(app, login_id, 0);
}

/// Connected again. Go on with a sign-in that was still going.
pub(super) fn resume(app: &mut App) {
    let session = app.features.accounts.login.session.as_mut();
    if let Some(session) = session.filter(|session| session.away) {
        session.away = false;
        session.looks += 1;
        let (id, looks) = (session.login_id.clone(), session.looks);
        look(app, id, looks);
    }
}

/// Replies come in behind other screens too, and those keep their focus.
fn showing(app: &App) -> bool {
    app.route == Route::Settings(Section::Accounts)
}

/// Whatever was pressed for this sign-in is gone. Another can start.
fn over(app: &mut App) {
    if showing(app) {
        app.follow = Some(("login-start".into(), &["login-buttons"]));
    }
}

/// A retry confirmed that a sign-in started. Go on with it.
pub(super) fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    let Ok(input) = item.value() else { return };
    let login = &app.features.accounts.login;
    if item.method != REMOTE_LOGIN_START.name()
        || login.starting
        || login.session.as_ref().is_some_and(Session::pending)
    {
        return;
    }
    let text = |from: &Value, name: &str| from[name].as_str().map(ToOwned::to_owned);
    if let (Some(login_id), Some(owner), Some(account)) = (
        text(value, "loginId"),
        text(&input, "ownerId"),
        text(&input, "accountId"),
    ) {
        follow(app, login_id, owner, account);
    }
}

/// The session a late reply or timer is about, if it still matters.
fn current<'a>(app: &'a mut App, login_id: &str) -> Option<&'a mut Session> {
    app.features
        .accounts
        .login
        .session
        .as_mut()
        .filter(|session| session.login_id == login_id && session.pending())
}

/// Read the sign-in once, then again shortly while it's pending. This goes
/// on behind other screens, since the person is in their browser meanwhile.
fn look(app: &mut App, login_id: String, looks: u64) {
    let session = current(app, &login_id);
    let Some(session) = session.filter(|session| !session.away && session.looks == looks) else {
        return;
    };
    // The server keeps how a sign-in ended, and its clock may have stopped
    // while this device slept, so only its answer settles this.
    let old = now_ms().saturating_sub(session.started) > LIFETIME_MS;
    let input = LoginId {
        login_id: login_id.clone(),
    };
    app.load(
        REMOTE_LOGIN_READ,
        input,
        None,
        move |app, result: Outcome<Report>| {
            let Some(session) = current(app, &login_id) else {
                return;
            };
            match result {
                Ok(report) => {
                    session.follow(report);
                    if session.state.known() == Some(LoginState::Connected) {
                        super::load_accounts(app);
                    }
                }
                // The server forgets sign-ins when it restarts.
                Err(failure) if failure.is("login_expired") || failure.is("not_found") => {
                    session.end(LoginState::Expired);
                }
                Err(failure) if old && !matches!(failure, Failure::Offline) => {
                    session.end(LoginState::Expired);
                }
                Err(failure) => {
                    // Don't keep a secret for a server that isn't there.
                    session.address = Address::None;
                    session.trouble = Some(failure);
                }
            }
            if current(app, &login_id).is_none() {
                over(app);
            } else {
                let link = app.link.clone();
                // The timer needs the runtime, so it's made on it.
                let wait = async { tokio::time::sleep(POLL).await };
                link.run(wait, move |app, ()| look(app, login_id, looks));
            }
        },
    );
}

fn cancel(app: &mut App) {
    let Some(session) = &mut app.features.accounts.login.session else {
        return;
    };
    if session.cancelling || !session.pending() {
        return;
    }
    session.cancelling = true;
    let login_id = session.login_id.clone();
    let input = CancelLogin {
        request_id: fresh_id(),
        login_id: login_id.clone(),
    };
    app.send(
        REMOTE_LOGIN_CANCEL,
        input,
        None,
        "Cancel sign-in",
        move |app, result| {
            let Some(session) = current(app, &login_id) else {
                return;
            };
            session.cancelling = false;
            match result {
                Ok(_) => {
                    session.end(LoginState::Cancelled);
                    over(app);
                }
                // Too late to cancel. The next look says how it went.
                Err(failure) if failure.is("login_closed") => {}
                Err(failure) => session.trouble = Some(failure),
            }
        },
    );
}

fn open(app: &mut App, tx: &mut Tx) {
    let Some(session) = &mut app.features.accounts.login.session else {
        return;
    };
    let Address::Ready(link) = &session.address else {
        return;
    };
    let id = session.login_id.clone();
    // The result's own words could quote the link, so only its outcome is kept.
    let asked = tx.open_url_redacted_then(link, move |app: &mut App, result, _| {
        if let Some(session) = current(app, &id) {
            session.stuck = result.is_err();
        }
    });
    session.stuck = asked.is_err();
}

fn copy(app: &mut App, tx: &mut Tx) {
    if let Some(Session {
        address: Address::Ready(link),
        ..
    }) = &app.features.accounts.login.session
    {
        // The clipboard forgets it after a minute.
        _ = tx.copy_secret(link.as_str(), COPIED);
        app.notify("Sign-in link copied. Paste it into your browser.");
    }
}

/// What a failed sign-in means and what to do.
fn explain(code: Option<&str>) -> &'static str {
    match code {
        Some("login_busy" | "login_port_busy") => {
            "Another sign-in is still open. Finish or cancel that one first."
        }
        Some("login_in_use") => {
            "That computer already has a sign-in for this agent. It’s protected and wasn’t replaced."
        }
        Some("login_unavailable") => {
            "That computer needs provider networking, Bubblewrap and the agent’s own program."
        }
        Some("login_unsupported") => {
            "That computer can’t do this. It needs Linux, a matching Lil Code server and a supported version of the agent’s program."
        }
        Some("login_declined") => "The provider declined the sign-in.",
        Some("account_mismatch" | "not_found") => {
            "That computer doesn’t have this account as a subscription yet. Let it sync, then try again."
        }
        Some("stale_group" | "forbidden") => "Pairing changed. Check both computers in Devices.",
        Some("owner_unavailable") => {
            "That computer can’t be reached. Check that it’s on, online and running Lil Code."
        }
        Some("login_unconfirmed") => {
            "The connection dropped at the last step. It may have worked, so check that computer first."
        }
        Some("mismatch") => {
            "The server answered about a different sign-in, so this one was dropped."
        }
        _ => "The agent’s program on that computer couldn’t confirm the sign-in.",
    }
}

pub(super) fn view(app: &App, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    if !offered(app) {
        return None;
    }
    let login = &app.features.accounts.login;
    let mut card = ui::card(k).child(ui::heading(
        k,
        "Sign in on another computer",
        "Sign a paired Linux computer in to a subscription, using the browser on this one.",
    ));
    let known = |failure: &&Failure| login.devices.is_some() && app.bannered(failure);
    let failure = login.devices_failure.as_ref();
    if let Some(failure) = failure.filter(|failure| !known(failure)) {
        card = card.child(ui::failure(k, failure).key("devices-failure"));
    }
    let Some(devices) = &login.devices else {
        return Some(match failure {
            Some(_) => card,
            None => card.child(ui::note(k, "Looking for paired computers…")),
        });
    };
    if devices.is_empty() {
        return Some(card.child(ui::note(
            k,
            "No other computers are paired. Pair one in Devices first.",
        )));
    }
    if eligible(app).next().is_none() {
        return Some(card.child(ui::note(
            k,
            "Add a Codex or Claude Code subscription account first.",
        )));
    }
    if let Some(session) = &login.session {
        card = card.child(progress(app, k, session));
        if session.pending() {
            return Some(card);
        }
    }
    let (device, account) = choice(app);
    let hosts = devices.iter().map(|device| {
        SelectOption::new(&device.device_id, &device.address).detail(device.last_sync.map_or_else(
            || "Never synced".into(),
            |at| format!("Synced {}", ui::ago(at, now_ms())),
        ))
    });
    let accounts = eligible(app).map(|entry| {
        SelectOption::new(&entry.account_id, ui::visible(&entry.name))
            .detail(agent_name(&entry.agent))
    });
    card = card
        .child(
            ui::field(
                k,
                "Computer",
                Select::options("login-host", hosts)
                    .marked(k)
                    .current(device.map(|device| device.device_id.as_str()))
                    .placeholder("Choose a computer")
                    .open_state(&login.host_picker, |app: &mut App| {
                        &mut app.features.accounts.login.host_picker
                    })
                    .appearance(SelectAppearance::Field)
                    .fill()
                    .label("Computer to sign in")
                    .on_choose(|app: &mut App, id: &str, _: &mut Tx| {
                        app.features.accounts.login.host = Some(id.into());
                    })
                    .build(k, layer),
            )
            .key("login-host-field"),
        )
        .child(
            ui::field(
                k,
                "Account",
                Select::options("login-account", accounts)
                    .marked(k)
                    .current(account.map(|entry| entry.account_id.as_str()))
                    .placeholder("Choose an account")
                    .open_state(&login.account_picker, |app: &mut App| {
                        &mut app.features.accounts.login.account_picker
                    })
                    .appearance(SelectAppearance::Field)
                    .fill()
                    .label("Account to sign in")
                    .on_choose(|app: &mut App, id: &str, _: &mut Tx| {
                        app.features.accounts.login.account = Some(id.into());
                    })
                    .build(k, layer),
            )
            .key("login-account-field"),
        );
    if let Some(failure) = &login.failure {
        card = card.child(match failure.code() {
            // These have a plainer explanation than the server's message.
            Some(code) if code.starts_with("login_") || code == "owner_unavailable" => {
                Callout::danger()
                    .wrap_anywhere()
                    .says("Sign-in didn’t start", explain(Some(code)))
                    .build(k)
                    .role("alert")
            }
            _ => ui::failure(k, failure),
        });
    }
    let ready = device.is_some() && account.is_some() && !login.starting;
    Some(card.child(row().key("login-actions").child(ui::button(
        k,
        "login-start",
        if login.starting {
            "Starting…"
        } else {
            "Start sign-in"
        },
        ButtonVariant::Contrast,
        ready,
        |app, _| start(app),
    ))))
}

fn progress(app: &App, k: &Kit, session: &Session) -> El {
    let state = &app.features.accounts;
    let account = state
        .entry(&session.account_id)
        .map_or_else(|| "this account".into(), |entry| ui::visible(&entry.name));
    let device = state
        .login
        .devices
        .iter()
        .flatten()
        .find(|device| device.device_id == session.owner_id)
        .map_or("that computer", |device| &device.address);
    use BadgeVariant::{Accent, Neutral, Success, Warning};
    let (name, detail, look) = match &session.state {
        Open::Unknown(name) => (
            format!("Unknown ({name})"),
            "This app is older than the server and doesn’t know this step. It keeps checking."
                .into(),
            Neutral,
        ),
        Open::Known(known) => {
            let (name, detail, look) = match known {
                LoginState::Starting => (
                    "Starting",
                    format!("Asking {device} to sign “{account}” in."),
                    Accent,
                ),
                LoginState::Waiting if matches!(session.address, Address::Unfamiliar) => (
                    "Can’t continue",
                    "The server sent an unfamiliar link, so it won’t be opened. Cancel, then update the app and server.".into(),
                    Warning,
                ),
                LoginState::Waiting => (
                    "Waiting for you",
                    "Open the sign-in page and finish there. The link works once and expires after 5 minutes.".into(),
                    Accent,
                ),
                LoginState::Verifying => {
                    ("Checking", format!("{device} is confirming the sign-in."), Accent)
                }
                LoginState::Connected => (
                    "Signed in",
                    format!("“{account}” is ready on {device}."),
                    Success,
                ),
                LoginState::Cancelled => ("Canceled", "Nothing changed.".into(), Neutral),
                LoginState::Expired => (
                    "Expired",
                    "Sign-in took too long or the server restarted. Start again.".into(),
                    Warning,
                ),
                LoginState::Failed => (
                    "Didn’t work",
                    explain(session.error.as_deref()).into(),
                    Warning,
                ),
            };
            (name.into(), detail, look)
        }
    };
    let mut body = col().key("login-progress").w_full().gap(10.0).child(
        row()
            .w_full()
            .gap(8.0)
            .items_start()
            .role("status")
            .label(format!("Sign-in: {name}. {detail}"))
            .child(Badge::new(name).variant(look).build(k))
            .child(
                text(detail)
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .wrap(),
            ),
    );
    if let Some(failure) = &session.trouble {
        body = body.child(ui::failure(k, failure).key("trouble"));
    }
    if !session.pending() {
        return body;
    }
    let checking = session.state.known() == Some(LoginState::Verifying);
    let mut actions = row().key("login-buttons").w_full().gap(8.0).flex_wrap();
    match &session.address {
        Address::Ready(_) => {
            actions = actions.child(ui::button(
                k,
                "login-open",
                "Open sign-in page",
                ButtonVariant::Contrast,
                true,
                open,
            ));
            if session.stuck {
                body = body.child(
                    ui::note(
                        k,
                        "The browser didn’t open. Copy the link and paste it there yourself. Don’t share it.",
                    )
                    .role("alert")
                    .key("stuck"),
                );
                actions = actions.child(ui::button(
                    k,
                    "login-copy",
                    "Copy sign-in link",
                    ButtonVariant::Neutral,
                    true,
                    copy,
                ));
            }
        }
        // It stays in place while it can't be pressed, so focus does too.
        Address::None if checking || session.trouble.is_some() => {
            actions = actions.child(ui::button(
                k,
                "login-open",
                "Open sign-in page",
                ButtonVariant::Contrast,
                false,
                open,
            ));
        }
        Address::Unfamiliar | Address::None => {}
    }
    actions = actions.child(ui::button(
        k,
        "login-cancel",
        if session.cancelling {
            "Canceling…"
        } else {
            "Cancel sign-in"
        },
        ButtonVariant::Ghost,
        // Once the browser has answered, the server accepts no cancel.
        !checking && !session.cancelling && app.allows(REMOTE_LOGIN_CANCEL, None),
        |app, _| cancel(app),
    ));
    body.child(actions)
}

#[cfg(test)]
impl Login {
    pub(super) fn session_id(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.login_id.as_str())
    }

    pub(super) fn going(&self) -> bool {
        self.session.as_ref().is_some_and(Session::pending)
    }

    pub(super) fn starting(&self) -> bool {
        self.starting
    }

    pub(super) fn ended_with(&self) -> Option<&str> {
        let session = self.session.as_ref();
        let code = session.and_then(|session| session.error.as_deref());
        code.or(self.failure.as_ref().and_then(Failure::code))
    }

    pub(super) fn address(&self) -> &str {
        &self.devices.as_ref().unwrap()[0].address
    }
}

/// A sign-in in any state, for tests that can't reach it with a real host.
#[cfg(test)]
pub(super) fn arrange(app: &mut App, state: &str, link: Option<&str>) {
    let (Some(device), Some(account)) = choice(app) else {
        panic!("pair a computer and add an account first");
    };
    let mut session = Session::new(
        "arranged".into(),
        device.device_id.clone(),
        account.account_id.clone(),
    );
    session.follow(Report {
        login_id: session.login_id.clone(),
        owner_id: session.owner_id.clone(),
        account_id: session.account_id.clone(),
        state: lil_rune_core::model::read(&serde_json::json!(state)).unwrap(),
        launch_url: link.map(Into::into),
        error: None,
    });
    app.features.accounts.login.session = Some(session);
}

/// Pretend the pending sign-in began this long ago, then look at it.
#[cfg(test)]
pub(super) fn age(app: &mut App, by_ms: u64) {
    let session = app.features.accounts.login.session.as_mut().unwrap();
    session.started -= by_ms;
    let (id, looks) = (session.login_id.clone(), session.looks);
    look(app, id, looks);
}

#[cfg(test)]
pub(super) fn fail_to_open(app: &mut App) {
    app.features.accounts.login.session.as_mut().unwrap().stuck = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "4b0b7a52-6f0f-4d3e-9d0a-2f1c3e5a7b9d";

    /// The command line's own cases, then the ones nearest to slipping by.
    #[test]
    fn only_the_servers_exact_local_link_can_be_opened() {
        for port in ["1455", "1024", "65535"] {
            assert!(local_launch(&format!("http://127.0.0.1:{port}/login/{ID}")));
        }
        let upper = ID.to_uppercase();
        let plain = ID.replace('-', "");
        for bad in [
            format!("http://example.org:1455/login/{ID}"),
            format!("http://127.0.0.1:80/login/{ID}"),
            format!("http://127.0.0.1:1455@other:8080/login/{ID}"),
            format!("file://127.0.0.1:1455/login/{ID}"),
            format!("http://127.0.0.1:1455/api/{ID}"),
            format!("http://127.0.0.1:1455/login/{ID}?redirect=other"),
            format!("http://localhost:1455/login/{ID}"),
            format!("http://[::1]:1455/login/{ID}"),
            format!("http://127.0.0.1:1455/login/{upper}"),
            format!("http://127.0.0.1:1455/login/{plain}"),
            format!("http://127.0.0.1:1455/login/{{{ID}}}"),
            format!("http://127.0.0.1:0/login/{ID}"),
            format!("http://127.0.0.1:01455/login/{ID}"),
            format!("http://127.0.0.1:+1455/login/{ID}"),
            format!("http://127.0.0.1:65536/login/{ID}"),
            format!("http://127.0.0.1:1455/login/{ID}/"),
            format!("http://127.0.0.1:1455/login/{ID}#top"),
            format!("http://127.0.0.1:1455/login/{ID}\n"),
            format!(" http://127.0.0.1:1455/login/{ID}"),
            format!("https://127.0.0.1:1455/login/{ID}"),
            format!("http://127.0.0.1/login/{ID}"),
            "http://127.0.0.1:1455/login/".into(),
        ] {
            assert!(!local_launch(&bad), "{bad}");
        }
    }

    fn session() -> Session {
        Session::new("l".into(), "d".into(), "a".into())
    }

    fn report(login_id: &str, state: &str) -> Report {
        Report {
            login_id: login_id.into(),
            owner_id: "d".into(),
            account_id: "a".into(),
            state: lil_rune_core::model::read(&serde_json::json!(state)).unwrap(),
            launch_url: Some(format!("http://127.0.0.1:1455/login/{ID}")),
            error: None,
        }
    }

    #[test]
    fn the_link_exists_only_while_waiting() {
        let mut session = session();
        session.follow(report("l", "waiting"));
        assert!(matches!(session.address, Address::Ready(_)));
        for state in [
            "verifying",
            "connected",
            "expired",
            "failed",
            "somethingNew",
        ] {
            session.follow(report("l", "waiting"));
            session.follow(report("l", state));
            assert!(matches!(session.address, Address::None), "{state}");
        }
        session.follow(report("l", "waiting"));
        session.end(LoginState::Cancelled);
        assert!(matches!(session.address, Address::None));
    }

    #[test]
    fn an_unknown_state_is_never_taken_as_finished() {
        let mut session = session();
        session.follow(report("l", "somethingNew"));
        assert!(session.pending());
    }

    #[test]
    fn a_report_about_another_sign_in_ends_this_one() {
        let mut session = session();
        session.follow(report("other", "waiting"));
        assert!(!session.pending() && matches!(session.address, Address::None));
        assert!(explain(session.error.as_deref()).contains("different sign-in"));
    }
}
