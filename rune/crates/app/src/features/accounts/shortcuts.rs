//! Shared keyboard shortcuts. The server stores any short text per action, so
//! another app's actions and spellings are shown and left alone.

use super::{change, effective};
use crate::ui::Says as _;
use crate::{App, ui};
use lil_rune_core::protocol::methods::PREFERENCES_SET;
use rune::{El, KeyEvent, Shortcut, ShortcutError, col, row, text};
use rune_kit::{ButtonVariant, Callout, Kit, ShortcutRecorder, ShortcutRecorderState};
use std::collections::BTreeMap;

/// Something this app does from the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    NewThread,
    Next,
    Previous,
    Back,
    Forward,
    Settings,
    Sidebar,
    Panel,
}

/// How many actions can be given other keys.
const COUNT: usize = 8;

impl Action {
    pub const ALL: [Self; COUNT] = [
        Self::NewThread,
        Self::Next,
        Self::Previous,
        Self::Back,
        Self::Forward,
        Self::Settings,
        Self::Sidebar,
        Self::Panel,
    ];

    /// The shared name after `shortcut.`.
    fn key(self) -> &'static str {
        match self {
            Self::NewThread => "newThread",
            Self::Next => "nextItem",
            Self::Previous => "previousItem",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Settings => "settings",
            Self::Sidebar => "sidebar",
            Self::Panel => "inspector",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::NewThread => "New conversation",
            Self::Next => "Next conversation",
            Self::Previous => "Previous conversation",
            Self::Back => "Go back",
            Self::Forward => "Go forward",
            Self::Settings => "Open settings",
            Self::Sidebar => "Show or hide the sidebar",
            Self::Panel => "Show or hide the panel",
        }
    }

    fn usual(self) -> &'static str {
        match self {
            Self::NewThread => "cmd+n",
            Self::Next => "cmd+shift+]",
            Self::Previous => "cmd+shift+[",
            Self::Back => "cmd+[",
            Self::Forward => "cmd+]",
            Self::Settings => "cmd+,",
            Self::Sidebar => "cmd+shift+b",
            Self::Panel => "cmd+alt+i",
        }
    }

    fn preference(self) -> String {
        format!("shortcut.{}", self.key())
    }
}

/// Keys the system and text fields need.
const RESERVED: [(&str, &str); 13] = [
    ("cmd+a", "Select all"),
    ("cmd+c", "Copy"),
    ("cmd+v", "Paste"),
    ("cmd+x", "Cut"),
    ("cmd+z", "Undo"),
    ("cmd+shift+z", "Redo"),
    ("cmd+h", "Hide the app"),
    ("cmd+m", "Minimize"),
    ("cmd+q", "Quit"),
    ("cmd+w", "Close the window"),
    ("cmd+tab", "Switch apps"),
    ("cmd+space", "Spotlight"),
    ("ctrl+cmd+s", "Show or hide the sidebar"),
];

#[derive(Default)]
pub(super) struct Recorders {
    states: [ShortcutRecorderState; COUNT],
    /// What the last refused chord already does.
    clash: Option<String>,
}

/// Which conversation ⌘1 to ⌘9 opens, counted down the list from zero. These
/// can't be reassigned, and a shared shortcut on the same keys wins.
pub fn place(app: &App, key: &KeyEvent) -> Option<usize> {
    if recording(app) {
        return None;
    }
    (1..=9usize).find_map(|n| {
        parse(&format!("cmd+{n}"))?
            .to_chord()
            .matches(key)
            .then_some(n - 1)
    })
}

/// While recording, the chord belongs to the recorder.
fn recording(app: &App) -> bool {
    let states = &app.features.accounts.recorders.states;
    states.iter().any(ShortcutRecorderState::is_recording)
}

/// Read a stored value. Other apps may write `Command-N`.
fn parse(value: &str) -> Option<Shortcut> {
    value.parse().ok().or_else(|| {
        value
            .to_ascii_lowercase()
            .replace('-', "+")
            .replace("command", "cmd")
            .replace("return", "enter")
            .replace("option", "alt")
            .replace("control", "ctrl")
            .parse()
            .ok()
    })
}

/// The shared spelling. The protocol's own examples say `cmd`.
fn spell(shortcut: &Shortcut) -> String {
    shortcut.to_string().replace("super", "cmd")
}

/// The keys that run this action now. An unreadable value leaves the default.
fn keys(shared: Option<&BTreeMap<String, String>>, action: Action) -> Option<Shortcut> {
    shared
        .and_then(|shared| shared.get(action.key()))
        .and_then(|value| parse(value))
        .or_else(|| parse(action.usual()))
}

/// The action a key press should run, using the shared shortcuts.
pub fn command(app: &App, key: &KeyEvent) -> Option<Action> {
    if recording(app) {
        return None;
    }
    let shared = app.shared.preferences.as_ref().map(|p| &p.shortcuts);
    Action::ALL
        .into_iter()
        .find(|action| keys(shared, *action).is_some_and(|keys| keys.to_chord().matches(key)))
        // The system's own sidebar keys keep working. They can't be reassigned.
        .or_else(|| {
            parse("ctrl+cmd+s")
                .is_some_and(|keys| keys.to_chord().matches(key))
                .then_some(Action::Sidebar)
        })
}

/// What already uses this chord, in words.
fn conflict(
    shared: &BTreeMap<String, String>,
    action: Action,
    wanted: &Shortcut,
) -> Option<String> {
    if let Some((_, what)) = RESERVED
        .iter()
        .find(|(keys, _)| parse(keys).as_ref() == Some(wanted))
    {
        return Some((*what).into());
    }
    let digit = |n: u8| parse(&format!("cmd+{n}")).as_ref() == Some(wanted);
    if (1..=9).any(digit) {
        return Some("Open a conversation by its place in the list".into());
    }
    if let Some(other) = Action::ALL
        .into_iter()
        .find(|other| *other != action && keys(Some(shared), *other).as_ref() == Some(wanted))
    {
        return Some(other.name().into());
    }
    shared
        .iter()
        .filter(|(name, _)| Action::ALL.iter().all(|known| known.key() != *name))
        .find(|(_, value)| parse(value).as_ref() == Some(wanted))
        .map(|(name, _)| format!("{name} in another app"))
}

/// Show stored values, unless the person is recording one now.
pub(super) fn sync(app: &mut App) {
    let shared = effective(app).map(|p| p.shortcuts);
    let states = &mut app.features.accounts.recorders.states;
    for (state, action) in states.iter_mut().zip(Action::ALL) {
        let now = keys(shared.as_ref(), action);
        if !state.is_recording() && state.shortcut() != now.as_ref() {
            *state = ShortcutRecorderState::new(now);
        }
    }
}

fn record(app: &mut App, action: Action, next: Option<&Shortcut>) -> Result<(), ShortcutError> {
    let Some(preferences) = effective(app) else {
        return Err(ShortcutError::NotRunning);
    };
    let value = match next {
        Some(next) => {
            if let Some(what) = conflict(&preferences.shortcuts, action, next) {
                app.features.accounts.recorders.clash = Some(what);
                return Err(ShortcutError::Conflict);
            }
            // The default is stored as a reset, so a later default applies.
            (parse(action.usual()).as_ref() != Some(next)).then(|| spell(next))
        }
        None => None,
    };
    change(app, [(action.preference(), value)]);
    Ok(())
}

pub(super) fn view(app: &App, k: &Kit, shared: &BTreeMap<String, String>) -> El {
    let allowed = app.allows(PREFERENCES_SET, None);
    let state = &app.features.accounts.recorders;
    let mut list = col().w_full().gap(14.0);
    let mut edged = k.clone();
    edged.c.border_base = ui::edge(k);
    for (index, action) in Action::ALL.into_iter().enumerate() {
        let clash = state.clash.clone().unwrap_or_default();
        let recorder = ShortcutRecorder::new(
            format!("shortcut-{}", action.key()),
            &state.states[index],
            move |app: &mut App| &mut app.features.accounts.recorders.states[index],
        )
        .label(format!("Shortcut: {}", action.name()))
        .width(220.0)
        .disabled(!allowed)
        .on_change(move |app: &mut App, next, _| record(app, action, next))
        .error_message(move |error, chord| {
            let chord = chord.map_or_else(|| "That".into(), Shortcut::menu_display);
            match error {
                ShortcutError::Conflict => format!("{chord} is already used for “{clash}”."),
                ShortcutError::Unsupported => format!("{chord} can’t be used as a shortcut."),
                ShortcutError::InvalidAccelerator(_) => {
                    format!("{chord} needs ⌘, ⌃ or ⌥ with it.")
                }
                _ => format!("{chord} couldn’t be saved."),
            }
        })
        .build(&edged);
        let stored = shared.get(action.key());
        // Level with the first line of the keys beside it.
        // In a narrow window the keys go below the name.
        let mut words = col()
            .pt(5.0)
            .grow(1.0)
            .shrink()
            .min_w(140.0)
            .gap(2.0)
            .child(
                text(action.name())
                    .font(k.ty.ui_medium)
                    .color(k.c.text_base)
                    .w_full()
                    .wrap_anywhere(),
            );
        if let Some(value) = stored.filter(|value| parse(value).is_none()) {
            words = words.child(ui::note(
                k,
                &format!("Set to “{value}”, which this app can’t read. The default applies."),
            ));
        }
        let mut line = row()
            .key(format!("shortcut-row-{}", action.key()))
            .w_full()
            .gap(10.0)
            .items_start()
            .flex_wrap()
            .child(words);
        if stored.is_some() {
            let name = format!("Reset {}", action.name());
            line = line.child(
                row().pt(3.0).child(
                    ui::button(
                        k,
                        &format!("shortcut-reset-{}", action.key()),
                        "Reset",
                        ButtonVariant::Ghost,
                        allowed,
                        move |app, _| {
                            app.focus = Some(format!("shortcut-{}", action.key()));
                            app.say.push(format!("Resetting {}", action.name()));
                            change(app, [(action.preference(), None)]);
                        },
                    )
                    .label(name),
                ),
            );
        }
        list = list.child(line.child(recorder));
    }
    for (index, action) in Action::ALL.into_iter().enumerate() {
        let mine = keys(Some(shared), action);
        let twin = Action::ALL[index + 1..]
            .iter()
            .find(|other| mine.is_some() && keys(Some(shared), **other) == mine);
        if let (Some(twin), Some(mine)) = (twin, mine) {
            list = list.child(
                Callout::warning()
                    .wrap_anywhere()
                    .says(
                        format!("{} does two things", mine.menu_display()),
                        format!(
                            "“{}” and “{}” share it, so only the first works. Change one of them.",
                            action.name(),
                            twin.name()
                        ),
                    )
                    .build(k)
                    .role("status")
                    .key(format!("shortcut-twin-{index}")),
            );
        }
    }
    list = list.child(ui::note(
        k,
        "⌘1 to ⌘9 open the first nine conversations in the list.",
    ));
    let foreign: Vec<_> = shared
        .iter()
        .filter(|(name, _)| Action::ALL.iter().all(|known| known.key() != *name))
        .collect();
    if !foreign.is_empty() {
        list = list.child(ui::note(
            k,
            "Other apps use these. They have no effect in this one.",
        ));
    }
    for (name, value) in foreign {
        let (preference, spoken) = (format!("shortcut.{name}"), name.clone());
        let shown = parse(value).map_or_else(|| value.clone(), |keys| keys.menu_display());
        list = list.child(
            row()
                .key(format!("shortcut-row-{name}"))
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    text(format!("{name}: {shown}"))
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    ui::button(
                        k,
                        &format!("shortcut-reset-{name}"),
                        "Reset",
                        ButtonVariant::Ghost,
                        allowed,
                        move |app, _| {
                            app.focus = Some("settings-tab-General".into());
                            app.say.push(format!("Resetting {spoken}"));
                            change(app, [(preference.clone(), None)]);
                        },
                    )
                    .label(format!("Reset {name}")),
                ),
        );
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(items: &[(&str, &str)]) -> BTreeMap<String, String> {
        items
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    #[test]
    fn every_default_and_reserved_chord_is_readable() {
        for action in Action::ALL {
            assert!(parse(action.usual()).is_some(), "{action:?}");
            assert!(
                conflict(&shared(&[]), action, &parse(action.usual()).unwrap()).is_none(),
                "{action:?}"
            );
        }
        for (keys, _) in RESERVED {
            assert!(parse(keys).is_some(), "{keys}");
        }
    }

    #[test]
    fn other_apps_spellings_are_read_and_ours_follow_the_protocol() {
        assert_eq!(parse("Command-Return"), parse("cmd+enter"));
        assert!(parse("Command-Return").is_some());
        assert_eq!(spell(&parse("cmd+n").unwrap()), "cmd+n");
        assert!(parse("the big red button").is_none());
    }

    #[test]
    fn a_chord_can_only_do_one_thing() {
        let find = |items: &[(&str, &str)], keys: &str| {
            conflict(&shared(items), Action::NewThread, &parse(keys).unwrap())
        };
        assert_eq!(find(&[], "cmd+,").as_deref(), Some("Open settings"));
        assert_eq!(find(&[], "cmd+c").as_deref(), Some("Copy"));
        assert!(find(&[], "cmd+4").is_some() && find(&[], "cmd+0").is_none());
        assert_eq!(
            find(&[("send", "Command-Return")], "cmd+enter").as_deref(),
            Some("send in another app")
        );
        // Moving settings away frees its old keys.
        assert_eq!(find(&[("settings", "cmd+;")], "cmd+,"), None);
        assert_eq!(find(&[], "cmd+shift+n"), None);
    }
}
