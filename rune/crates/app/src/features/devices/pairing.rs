//! The device group. One device founds it and alone can invite or remove.
//! An invitation is a bearer secret, so it stays in memory, is masked on
//! screen and is dropped once it's used, replaced, dismissed or expired.

use crate::ui::Says as _;
use crate::{
    App, Route, Section,
    app::{Confirm, EMPTY, Outcome, now_ms},
    ui,
};
use lil_rune_core::{
    Failure, Gate, Prepared, fresh_id,
    protocol::{
        Ack, Invitation, Invite, Join, RemoveDevice,
        methods::{DEVICE_INVITE, DEVICE_JOIN, DEVICE_LIST, DEVICE_REVOKE},
    },
};
use rune::{El, TextEdit, Tx, col, row, text};
use rune_kit::{Badge, BadgeVariant, ButtonVariant, Callout, ControlSize, Kit, TextInput};
use serde::Deserialize;
use serde_json::Value;
use std::{net::SocketAddr, time::Duration};
use tokio::task::AbortHandle;
use zeroize::{Zeroize, Zeroizing};

/// The server records contact at most every 30 seconds, so allow a few misses.
const RECENT_MS: u64 = 120_000;
/// Contact alone sends no hint. Look again at the rate the server records it.
const CONTACT: Duration = Duration::from_secs(30);

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Member {
    pub device_id: String,
    pub address: String,
    #[serde(default)]
    pub last_sync: Option<u64>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Group {
    pub device_id: String,
    pub founder_id: String,
    pub devices: Vec<Member>,
    #[serde(default)]
    pub revoked: Vec<String>,
}

impl Group {
    fn leads(&self) -> bool {
        self.device_id == self.founder_id
    }

    /// Whether this profile was ever in a group with another device. It can
    /// only join one before that.
    fn paired(&self) -> bool {
        !self.leads() || self.devices.len() > 1 || !self.revoked.is_empty()
    }

    fn ids(&self) -> Vec<String> {
        self.devices.iter().map(|d| d.device_id.clone()).collect()
    }

    fn silent(&self) -> Vec<String> {
        let others = self
            .devices
            .iter()
            .filter(|d| d.device_id != self.device_id);
        let silent = others.filter(|d| d.last_sync.is_none());
        silent.map(|d| d.device_id.clone()).collect()
    }

    fn own_address(&self) -> Option<&str> {
        let own = self
            .devices
            .iter()
            .find(|d| d.device_id == self.device_id)?;
        Some(&own.address)
    }

    /// Only programs on this computer can reach a loopback address.
    fn local_only(&self) -> bool {
        self.own_address()
            .and_then(|a| a.parse::<SocketAddr>().ok())
            .is_some_and(|a| a.ip().is_loopback())
    }
}

pub(super) struct Shown {
    /// Names this invitation for its timer. Not the secret.
    id: String,
    pub code: Zeroizing<String>,
    pub expires_at: u64,
    revealed: bool,
    /// Who was in the group when it was made, to notice when it's used. None
    /// until the group is first read.
    members: Option<Vec<String>>,
    /// Members this device had never heard from then. Hearing from one may mean
    /// that it used this code after an earlier try was cut short.
    silent: Option<Vec<String>>,
    /// Who had been removed before it was asked for, to notice another
    /// removal. None until the group is first read.
    revoked: Option<Vec<String>>,
    /// This device's address then. Another one ends the invitation.
    address: Option<String>,
    /// One of the silent members was heard from since.
    heard: bool,
    /// It was made some time ago, and what happened since isn't known.
    unsure: bool,
}

/// How things were when an invitation was asked for.
struct Asked {
    id: String,
    revoked: Vec<String>,
    address: Option<String>,
}

#[derive(Default)]
pub(super) struct State {
    gate: Gate,
    pub group: Option<Group>,
    pub failure: Option<Failure>,

    pub invitation: Option<Shown>,
    pub inviting: bool,
    asked: Option<Asked>,
    pub invite_failure: Option<Failure>,

    pub code: Code,
    pub joining: bool,
    pub join_failure: Option<Failure>,

    pub removing: Option<String>,
    pub remove_failure: Option<Failure>,

    watch: Option<AbortHandle>,
}

/// A masked field that wipes what it held.
pub(super) struct Code(pub TextEdit);

impl Default for Code {
    fn default() -> Self {
        Self(TextEdit::new("").secure())
    }
}

impl State {
    pub fn settled(&mut self) {
        for failure in [
            &mut self.invite_failure,
            &mut self.join_failure,
            &mut self.remove_failure,
        ] {
            crate::features::clear(failure);
        }
    }

    pub fn forget(&mut self) {
        self.stop();
        *self = Self {
            invitation: self.invitation.take(),
            asked: self.asked.take(),
            code: std::mem::take(&mut self.code),
            ..Self::default()
        };
    }

    /// Stop checking for contact while nobody's looking.
    pub fn stop(&mut self) {
        if let Some(watch) = self.watch.take() {
            watch.abort();
        }
    }
}

fn state(app: &mut App) -> &mut State {
    &mut app.features.devices.pairing
}

/// Enough of the ID to tell devices apart. The protocol has no names.
pub(super) fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

/// Whether the server opened its connection for other devices at all.
fn listens(app: &App) -> bool {
    app.api
        .as_ref()
        .is_some_and(|api| api.has_capability("directSync"))
}

// Loading

pub(super) fn load(app: &mut App) {
    if !app.allows(DEVICE_LIST, None) {
        return;
    }
    let Some(ticket) = state(app).gate.begin() else {
        return;
    };
    app.load(
        DEVICE_LIST,
        EMPTY,
        None,
        move |app, result: Outcome<Group>| {
            let Some(again) = state(app).gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(group) => show(app, group),
                Err(failure) => state(app).failure = Some(failure),
            }
            if again {
                load(app);
            }
        },
    );
}

fn show(app: &mut App, group: Group) {
    let state = state(app);
    state.failure = None;
    let address = group.own_address().map(str::to_owned);
    let ended = state.invitation.take_if(|shown| {
        let before = shown.address.take().or_else(|| address.clone());
        shown.address.clone_from(&before);
        address.is_some() && address != before
    });
    if let Some(shown) = &mut state.invitation {
        shown.revoked.get_or_insert_with(|| group.revoked.clone());
        let silent = group.silent();
        let before = shown.silent.get_or_insert_with(|| silent.clone());
        let known = group.ids();
        shown.heard |= (before.iter()).any(|id| known.contains(id) && !silent.contains(id));
    }
    let joined = state.invitation.as_mut().and_then(|shown| {
        let known = shown.members.get_or_insert_with(|| group.ids());
        group.ids().into_iter().find(|id| !known.contains(id))
    });
    state.group = Some(group);
    if joined.is_some() {
        // It works once, so there's nothing left to keep.
        state.invitation = None;
    }
    if ended.is_some() {
        app.notify("The invitation ended, because this device’s address changed");
        app.follow = Some(("device-invite".into(), &["devices-invitation"]));
    }
    if let Some(id) = joined {
        app.notify(format!("Device {} joined", short(&id)));
        app.follow = Some(("device-invite".into(), &["devices-invitation"]));
    }
}

pub(super) fn watch(app: &mut App) {
    state(app).stop();
    let wait = async { tokio::time::sleep(CONTACT).await };
    let watch = app.link.run(wait, |app, ()| {
        if state(app).watch.is_some() {
            load(app);
            watch(app);
        }
    });
    state(app).watch = Some(watch);
}

// Actions

/// A removal ends every invitation the server has by then. One made before its
/// answer could be either, so none is made until that's known.
fn removing(app: &App) -> bool {
    app.features.devices.pairing.removing.is_some() || app.awaits(DEVICE_REVOKE.name())
}

/// Why no invitation can be made now.
fn waits(app: &App, k: &Kit) -> Option<El> {
    let unclear = app.features.devices.pairing.removing.is_none() && removing(app);
    unclear.then(|| {
        ui::note(
            k,
            "First settle the unconfirmed removal of a device. It would cancel a new invitation.",
        )
    })
}

pub(super) fn invite(app: &mut App) {
    if removing(app) {
        return;
    }
    let state = state(app);
    if std::mem::replace(&mut state.inviting, true) {
        return;
    }
    state.invite_failure = None;
    let request_id = fresh_id();
    let id = request_id.clone();
    state.asked = state.group.as_ref().map(|group| Asked {
        id: id.clone(),
        revoked: group.revoked.clone(),
        address: group.own_address().map(str::to_owned),
    });
    app.send(
        DEVICE_INVITE,
        Invite { request_id },
        None,
        "Create an invitation",
        move |app, result: Outcome<Invitation>| {
            let state = self::state(app);
            state.inviting = false;
            match result {
                // The latest invitation replaces any earlier one.
                Ok(made) => {
                    offer(app, id, made, false);
                    app.reveal = Some("invitation-copy".into());
                }
                Err(failure) => {
                    state.invite_failure = Some(failure);
                    if state.invitation.is_none() {
                        app.follow = Some(("device-invite".into(), &["devices-invite"]));
                    }
                    load(app);
                }
            }
        },
    );
}

fn offer(app: &mut App, id: String, mut made: Invitation, late: bool) {
    made.qr_svg.zeroize();
    let state = state(app);
    let asked = state.asked.take_if(|asked| asked.id == id);
    state.invitation = Some(Shown {
        unsure: late && asked.is_none(),
        address: asked.as_ref().and_then(|asked| asked.address.clone()),
        revoked: asked.map(|asked| asked.revoked),
        id: id.clone(),
        code: Zeroizing::new(made.code),
        expires_at: made.expires_at,
        revealed: false,
        members: state.group.as_ref().map(Group::ids),
        silent: state.group.as_ref().map(Group::silent),
        heard: false,
    });
    tick(app, id);
}

/// A command whose first answer was lost. An invitation is shown unless
/// there's a newer one, since a code that works shouldn't exist out of sight.
pub(super) fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    if item.method == DEVICE_REVOKE.name() {
        // The server cancels open invitations with the removal.
        state(app).invitation = None;
    }
    if item.method != DEVICE_INVITE.name() || app.ended(item, DEVICE_REVOKE.name()) {
        return;
    }
    if let Ok(made) = Invitation::deserialize(value) {
        let shown = state(app).invitation.as_ref();
        if shown.is_some_and(|shown| shown.expires_at > made.expires_at) {
            return;
        }
        state(app).invite_failure = None;
        offer(app, item.request_id.clone(), made, true);
        // The group may be out of date, or not read yet.
        load(app);
        if app.route != Route::Settings(Section::Devices) {
            app.notify("The invitation is in Settings, under Devices");
        }
    }
}

/// A removal that worked ended the invitation shown, since none can be made
/// while one is open.
pub(super) fn checked(app: &mut App, item: &Prepared) {
    let Ok(input) = item.value() else { return };
    let state = state(app);
    let gone = |group: &Group| {
        let mut revoked = group.revoked.iter();
        revoked.any(|id| input["deviceId"] == **id)
    };
    if item.method == DEVICE_REVOKE.name() && state.group.as_ref().is_some_and(gone) {
        state.invitation = None;
    }
}

/// Why the code may not work, if so. A removal from elsewhere doesn't say
/// whether it came before or after.
fn doubt(state: &State, shown: &Shown) -> Option<&'static str> {
    let before = shown.revoked.as_ref();
    let removed = state
        .group
        .as_ref()
        .zip(before)
        .is_some_and(|(group, before)| group.revoked.iter().any(|id| !before.contains(id)));
    if removed {
        Some(
            "A device was removed. If that was after this code was made, the code no longer works. Replace it to be sure.",
        )
    } else if shown.heard {
        Some(
            "A device that joined earlier is in contact now. If it used this code, the code no longer works. Replace it to be sure.",
        )
    } else if shown.unsure {
        Some(
            "This code was made a while ago. If a device was removed since, the code no longer works. Replace it to be sure.",
        )
    } else {
        None
    }
}

/// Count down once a second, then forget the code.
fn tick(app: &mut App, id: String) {
    let state = state(app);
    let Some(shown) = state.invitation.as_ref().filter(|s| s.id == id) else {
        return;
    };
    if shown.expires_at <= now_ms() {
        state.invitation = None;
        app.notify("The invitation expired");
        app.follow = Some(("device-invite".into(), &["devices-invitation"]));
        return;
    }
    let wait = async { tokio::time::sleep(Duration::from_secs(1)).await };
    app.link.run(wait, move |app, ()| tick(app, id));
}

fn copy(app: &mut App, tx: &mut Tx) {
    let Some(shown) = &state(app).invitation else {
        return;
    };
    let left = shown.expires_at.saturating_sub(now_ms());
    // Kept out of clipboard histories and cleared when it stops working.
    let _held = tx.copy_secret(shown.code.as_str(), Duration::from_millis(left));
    app.notify("Invitation copied. It’s cleared from the clipboard when it expires.");
}

fn ask_join(app: &mut App) {
    if state(app).code.0.text.trim().is_empty() || state(app).joining {
        return;
    }
    app.ask(Confirm {
        title: "Join this group?".into(),
        body: "Every device in it gets this device’s accounts, API keys, conversations and \
               projects, now and later, and can start work here. This server can’t leave the \
               group or join another one afterwards."
            .into(),
        action: "Join group".into(),
        danger: false,
        run: Box::new(|app| {
            // Shown again if it's refused. Otherwise the list below takes over.
            app.focus = Some("join-code".into());
            join(app);
        }),
    });
}

fn join(app: &mut App) {
    let state = state(app);
    let code = state.code.0.text.trim().to_owned();
    state.code.0.clear();
    if code.is_empty() || std::mem::replace(&mut state.joining, true) {
        return;
    }
    state.join_failure = None;
    let input = Join {
        request_id: fresh_id(),
        code,
    };
    app.send(
        DEVICE_JOIN,
        input,
        None,
        "Join a device group",
        |app, result: Outcome<Ack>| {
            let state = self::state(app);
            state.joining = false;
            match result {
                Ok(_) => {
                    app.notify("This device joined the group");
                    // Only the founder can invite, and that isn't this device.
                    app.follow = Some(("settings-tab-Devices".into(), &["devices-join"]));
                }
                Err(failure) => {
                    state.join_failure = Some(failure);
                    app.reveal = Some("devices-join/failure".into());
                }
            }
            load(app);
        },
    );
}

fn ask_remove(app: &mut App, id: String) {
    app.ask(Confirm {
        title: format!("Remove device {}?", short(&id)),
        body: format!("This is device {}.\n\nIt stops syncing and can’t start work here. Other devices stop accepting it when \
               they next connect.\n\nIt keeps every conversation, file and API key it already \
               has. Replace any API key it shouldn’t use with the provider. It can’t rejoin \
               with the same profile.", ui::visible(&id)),
        action: "Remove device".into(),
        danger: true,
        run: Box::new(move |app| {
            app.focus = Some("device-invite".into());
            remove(app, id);
        }),
    });
}

fn remove(app: &mut App, id: String) {
    let state = state(app);
    if state.removing.is_some() {
        return;
    }
    state.removing = Some(id.clone());
    state.remove_failure = None;
    let name = short(&id);
    let label = format!("Remove device {name}");
    let input = RemoveDevice {
        request_id: fresh_id(),
        device_id: id,
    };
    app.send(
        DEVICE_REVOKE,
        input,
        None,
        label,
        move |app, result: Outcome<Ack>| {
            let state = self::state(app);
            state.removing = None;
            match result {
                Ok(_) => {
                    // The server cancels open invitations with the removal.
                    state.invitation = None;
                    app.notify(format!("Device {name} removed"));
                }
                Err(failure) => {
                    state.remove_failure = Some(failure);
                    // An invitation may still be where the button to make one was.
                    app.follow = Some(("settings-tab-Devices".into(), &["devices-list"]));
                }
            }
            load(app);
        },
    );
}

// Views

pub(super) fn view(app: &App, k: &Kit) -> El {
    let state = &app.features.devices.pairing;
    if !app.allows(DEVICE_LIST, None) {
        return ui::empty(
            k,
            "Only the owner can see devices",
            "This connection doesn’t have the server’s owner access. Connect with the owner token to pair or remove devices.",
        );
    }
    let mut page = col().w_full().gap(20.0).child(ui::heading(
        k,
        "Devices",
        "Paired devices sync directly with each other over an encrypted connection.",
    ));
    let known = |failure: &&Failure| state.group.is_some() && app.bannered(failure);
    if let Some(failure) = state.failure.as_ref().filter(|f| !known(f)) {
        page = page.child(
            col()
                .key("devices-trouble")
                .w_full()
                .gap(8.0)
                .child(ui::failure(k, failure))
                .child(row().key("devices-reload-row").child(ui::button(
                    k,
                    "devices-reload",
                    "Try again",
                    ButtonVariant::Neutral,
                    !state.gate.busy(),
                    |app, _| {
                        app.pass("devices-reload", "settings-tab-Devices");
                        load(app);
                    },
                ))),
        );
    }
    let Some(group) = &state.group else {
        if state.failure.is_none() {
            page = page.child(ui::loading(k, "Loading devices"));
        }
        return page;
    };
    page = page.children(reach(app, group, k));
    page = page.child(members(app, group, k));
    page = page.child(inviting(app, group, k));
    page = page.child(joining(app, group, k));
    if !group.revoked.is_empty() {
        page = page.child(removed(group, k));
    }
    page
}

/// Why another computer couldn't connect right now.
fn reach(app: &App, group: &Group, k: &Kit) -> Option<El> {
    let (title, words) = if !listens(app) {
        (
            "This server isn’t listening for devices",
            "It was started offline, so nothing syncs and you can’t pair. Restart it with device \
             connections on.",
        )
    } else if group.local_only() && group.paired() {
        (
            "Only this computer can connect",
            "This server listens on a local address, and a paired server keeps its address. To \
             pair other computers, connect to a server with a new data folder and a private network \
             address.",
        )
    } else if group.local_only() {
        (
            "Other computers can’t connect yet",
            "This server only listens on this computer. Before you pair another one, set a device \
             address on your private network and restart the server.",
        )
    } else {
        return None;
    };
    Some(
        Callout::warning()
            .wrap_anywhere()
            .says(title, words)
            .child(
                row()
                    .key("devices-connection-row")
                    .py(4.0)
                    .child(ui::button(
                        k,
                        "devices-connection",
                        "Connection settings",
                        ButtonVariant::Neutral,
                        true,
                        |app, _| app.open_settings(Section::Connection),
                    )),
            )
            .build(k)
            .key("devices-reach")
            .role("status"),
    )
}

fn members(app: &App, group: &Group, k: &Kit) -> El {
    let state = &app.features.devices.pairing;
    let mut devices: Vec<_> = group.devices.iter().collect();
    devices.sort_by_key(|d| (d.device_id != group.device_id, &d.device_id));
    let mut list = col()
        .key("devices-list")
        .w_full()
        .role("list")
        .label("Paired devices")
        .radius(k.radius.md)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak);
    for (index, device) in devices.into_iter().enumerate() {
        if index > 0 {
            list = list.child(col().w_full().h(1.0).fill(k.c.border_weak));
        }
        list = list.child(member(app, group, device, k));
    }
    col()
        .key("devices-members")
        .w_full()
        .gap(8.0)
        .child(list)
        .children(state.remove_failure.as_ref().map(|f| ui::failure(k, f)))
}

fn member(app: &App, group: &Group, device: &Member, k: &Kit) -> El {
    let own = device.device_id == group.device_id;
    let founder = device.device_id == group.founder_id;
    let name = if own {
        "This device".to_owned()
    } else {
        format!("Device {}", short(&device.device_id))
    };
    let role = if founder { "Founder" } else { "Full member" };
    let (contact, variant) = if own {
        (None, BadgeVariant::Neutral)
    } else {
        match device.last_sync {
            None => (Some("No contact yet".to_owned()), BadgeVariant::Neutral),
            Some(then) => {
                let now = now_ms();
                match now.saturating_sub(then) {
                    0..RECENT_MS => (Some("In contact".into()), BadgeVariant::Success),
                    _ => (
                        Some(format!("Last contact {} ago", ui::ago(then, now))),
                        BadgeVariant::Neutral,
                    ),
                }
            }
        }
    };
    let detail = if founder {
        "Can invite and remove devices."
    } else {
        "Syncs everything and can start work on the others."
    };
    let about = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(3.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(text(name.clone()).font(k.ty.ui_medium).color(k.c.text_base))
                .child(Badge::new(role).build(k))
                .children(contact.map(|words| Badge::new(words).variant(variant).build(k))),
        )
        .child(ui::note(k, detail))
        .child(
            text(device.device_id.clone())
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w_full()
                .truncate_middle()
                .selectable(true),
        )
        .child(
            text(device.address.clone())
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w_full()
                .truncate_middle()
                .selectable(true),
        );
    let mut line = row()
        .key(format!("device-{}", device.device_id))
        .role("listitem")
        .label(name.clone())
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .center_y()
        .child(about);
    if group.leads() && !own {
        let state = &app.features.devices.pairing;
        let busy = state.removing.as_ref() == Some(&device.device_id);
        let id = device.device_id.clone();
        line = line.child(
            rune_kit::Button::new(if busy { "Removing…" } else { "Remove" })
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .disabled(
                    state.removing.is_some() || state.inviting || !app.allows(DEVICE_REVOKE, None),
                )
                .on_press(move |app: &mut App| ask_remove(app, id.clone()))
                .build(k)
                .key(format!("remove-{}", device.device_id))
                .label(format!("Remove {name}")),
        );
    }
    line
}

fn title(k: &Kit, words: &str) -> El {
    text(words.to_owned())
        .key("title")
        .font(k.ty.ui_medium)
        .color(k.c.text_base)
}

fn inviting(app: &App, group: &Group, k: &Kit) -> El {
    let state = &app.features.devices.pairing;
    let card = ui::card(k)
        .key("devices-invite")
        .child(title(k, "Invite a device"));
    if !group.leads() {
        let founder = short(&group.founder_id);
        return card.child(ui::note(
            k,
            &format!("Only the founder, device {founder}, can invite or remove devices."),
        ));
    }
    if let Some(shown) = &state.invitation {
        return invitation(app, shown, k);
    }
    card.child(ui::note(
        k,
        "Invite only a computer you control and fully trust. It joins as a full member and gets \
         every account and API key, all conversations and attachments, and your projects, \
         including ones you add later. It can start work on this device.",
    ))
    .child(ui::note(
        k,
        "You can’t share just one project this way. Give an app limited access from Connection \
         instead. Repositories and Codex or Claude sign-ins stay on each computer.",
    ))
    .children(state.invite_failure.as_ref().map(|f| ui::failure(k, f)))
    .child(row().key("device-invite-row").child(ui::button(
        k,
        "device-invite",
        if state.inviting {
            "Creating…"
        } else {
            "Create invitation"
        },
        ButtonVariant::Contrast,
        !state.inviting && !removing(app) && listens(app) && app.allows(DEVICE_INVITE, None),
        |app, tx| {
            invite(app);
            tx.focus_when_shown("invitation-copy", tx.by_keys());
        },
    )))
    .children(waits(app, k))
}

fn invitation(app: &App, shown: &Shown, k: &Kit) -> El {
    let state = &app.features.devices.pairing;
    let left = shown.expires_at.saturating_sub(now_ms()).div_ceil(1000);
    let mut code = text(shown.code.to_string())
        .secure()
        .font(k.ty.mono)
        .color(k.c.text_base)
        .w_full()
        .label("Invitation code");
    if shown.revealed {
        code = code.revealed(true).wrap_anywhere();
    }
    ui::card(k)
        .key("devices-invitation")
        .role("group")
        .label("Invitation")
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(title(k, "Invitation ready").grow(1.0))
                .child(
                    text(format!("Expires in {}:{:02}", left / 60, left % 60))
                        .font(k.ty.ui)
                        .color(k.c.text_muted),
                ),
        )
        .child(
            Callout::warning().wrap_anywhere()
                .title("Anyone with this code can join")
                .description(
                    "They’d get your accounts, API keys and history. Send it privately and keep it \
                     out of chats, logs and screenshots.",
                )
                .build(k),
        )
        .children(doubt(state, shown).map(|words| {
            ui::note(k, words)
            .key("invitation-doubt")
            .role("status")
        }))
        .child(
            col()
                .w_full()
                .padding(12.0)
                .radius(k.radius.sm)
                .fill(k.c.bg_base)
                .border(1.0, k.c.border_weak)
                .child(code),
        )
        .child(ui::note(
            k,
            "On the other computer, open Settings › Devices on a server that hasn’t been paired and \
             paste it under Join a group. It works once.",
        ))
        .children(state.invite_failure.as_ref().map(|f| ui::failure(k, f)))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .key("invitation-buttons")
                .child(ui::button(
                    k,
                    "invitation-copy",
                    "Copy code",
                    ButtonVariant::Contrast,
                    true,
                    copy,
                ))
                .child(ui::button(
                    k,
                    "invitation-reveal",
                    if shown.revealed {
                        "Hide code"
                    } else {
                        "Show code"
                    },
                    ButtonVariant::Neutral,
                    true,
                    |app, _| {
                        if let Some(shown) = &mut self::state(app).invitation {
                            shown.revealed = !shown.revealed;
                        }
                        app.keep = Some("devices-invitation");
                    },
                ))
                .child(ui::button(
                    k,
                    "invitation-replace",
                    if state.inviting {
                        "Replacing…"
                    } else {
                        "Replace"
                    },
                    ButtonVariant::Neutral,
                    !state.inviting && !removing(app) && app.allows(DEVICE_INVITE, None),
                    |app, tx| {
                        invite(app);
                        tx.focus_when_shown("invitation-copy", tx.by_keys());
                    },
                ))
                .child(ui::button(
                    k,
                    "invitation-dismiss",
                    "Dismiss",
                    ButtonVariant::Ghost,
                    true,
                    |app, tx| {
                        self::state(app).invitation = None;
                        ui::land(tx, "device-invite", tx.by_keys());
                    },
                )),
        )
        .child(
            text("Dismissing only forgets it here. To cancel it, replace it.")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w_full()
                .wrap_anywhere(),
        )
        .children(waits(app, k))
}

fn joining(app: &App, group: &Group, k: &Kit) -> El {
    let state = &app.features.devices.pairing;
    let card = ui::card(k)
        .key("devices-join")
        .child(title(k, "Join a group"));
    if group.paired() {
        return card.child(ui::note(
            k,
            "This server belongs to a group for good. To join a different one, start another server with an empty data folder and connect to it by address.",
        ));
    }
    let ready = !state.joining && listens(app) && app.allows(DEVICE_JOIN, None);
    let field = TextInput::new(&state.code.0)
        .secure()
        .label("Invitation")
        .placeholder("Paste the invitation code")
        .spellcheck(false)
        .width(None)
        .disabled(!ready)
        .on_edit(|app: &mut App| &mut self::state(app).code.0)
        .on_change(|app: &mut App, _: &mut Tx| self::state(app).join_failure = None)
        .on_submit(|app: &mut App, _: &mut Tx| ask_join(app))
        .build(k)
        .key("join-code");
    card.child(ui::note(
        k,
        "Paste an invitation from the group’s founder. Both ways, the devices share accounts, API \
         keys, conversations, attachments and projects, and can start work on each other. Joining \
         is permanent for this server.",
    ))
    .child(ui::field(k, "Invitation", field))
    .children(state.join_failure.as_ref().map(|f| refused(k, f)))
    .child(row().key("join-actions").child(ui::button(
        k,
        "device-join",
        if state.joining {
            "Joining…"
        } else {
            "Join…"
        },
        ButtonVariant::Contrast,
        ready && !state.code.0.text.trim().is_empty(),
        |app, _| ask_join(app),
    )))
}

fn refused(k: &Kit, failure: &Failure) -> El {
    let words = match failure.code() {
        Some("pairing_failed") => {
            "The code may be wrong, used or expired, or the other device can’t be reached. Check \
             that both servers are running, then ask for a new invitation. If the other device \
             already lists this one, don’t remove it there: a removed device can’t join again."
        }
        Some("already_paired") => {
            "This server is in a group or made an invitation in the last five minutes. Wait for \
             that to expire. A server that joined a group can’t leave it for another."
        }
        _ => return ui::failure(k, failure),
    };
    Callout::danger()
        .wrap_anywhere()
        .says("Couldn’t join", words)
        .build(k)
        .role("alert")
        .key("failure")
}

fn removed(group: &Group, k: &Kit) -> El {
    let mut list = col()
        .key("devices-removed")
        .w_full()
        .gap(6.0)
        .role("list")
        .label("Removed devices");
    for id in &group.revoked {
        list = list.child(
            row()
                .role("listitem")
                .label(format!("Removed device {}", short(id)))
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(format!("Device {}", short(id)))
                        .font(k.ty.ui)
                        .color(k.c.text_muted),
                )
                .child(
                    Badge::new("Removed")
                        .variant(BadgeVariant::Neutral)
                        .build(k),
                ),
        );
    }
    col()
        .w_full()
        .gap(8.0)
        .child(title(k, "Removed"))
        .child(ui::note(
            k,
            "These devices can’t rejoin. They may still hold what they synced before.",
        ))
        .child(list)
}
