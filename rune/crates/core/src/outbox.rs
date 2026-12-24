//! Freeze each command before sending it. Save it privately until the server
//! confirms or definitively rejects it, so a retry is always the same request.

use crate::{Authority, Failure};
use lil_code_protocol::methods::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};
use zeroize::Zeroizing;

/// A new request ID for a new intention. Never reuse one for changed input.
pub fn fresh_id() -> String {
    format!("rune-{}", uuid::Uuid::new_v4())
}

/// An exact command: its method, serialized body, request ID and authority.
#[derive(Clone, Serialize, Deserialize)]
pub struct Prepared {
    pub method: String,
    pub request_id: String,
    /// What the person asked for, in their words. Never holds a secret.
    pub label: String,
    pub authority: Authority,
    pub(crate) body: Zeroizing<String>,
    /// Which client sent it, as the server sees it. A repeated request is
    /// recognized only from the same one. Empty until [`crate::Api::prepare`]
    /// fills it in, which every command of the app goes through.
    pub(crate) issue: String,
    /// When the person asked, in nanoseconds since 1970. Never the same twice,
    /// so of two choices about one thing it's clear which is newer.
    pub made: u64,
    /// A newer choice was confirmed since, and repeating this could undo it.
    #[serde(default)]
    pub outdated: bool,
    /// The server did it, but the app had disconnected and never showed what
    /// came of it. Sending it again only returns the same answer.
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub place: Place,
    #[serde(skip)]
    pub(crate) private: bool,
}

/// Where a command acts. A project's work goes wherever the project points by
/// the time it's sent again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    /// It doesn't depend on a folder.
    #[default]
    Any,
    /// It does, and the app couldn't tell on which.
    Unknown,
    /// The project, and its folder at the time.
    At(String, Option<String>),
}

/// Commands whose input is a secret or raw keystrokes. They're retried from
/// memory only and never written to disk.
const PRIVATE: [&str; 4] = [
    "account.save",
    "device.join",
    "terminal.input",
    "terminal.resize",
];

impl Prepared {
    pub fn new<I: Serialize, O>(
        method: Method<I, O>,
        input: &I,
        authority: Authority,
        label: impl Into<String>,
    ) -> Result<Self, Failure> {
        let unusable = || Failure::Invalid("This action can’t be prepared.".into());
        let body = serde_json::to_value(input).map_err(|_| unusable())?;
        let request_id = body
            .get("requestId")
            .and_then(Value::as_str)
            .ok_or_else(unusable)?;
        if request_id.is_empty() || request_id.len() > 128 || !method.info().mutation {
            return Err(unusable());
        }
        Ok(Self {
            method: method.name().into(),
            request_id: request_id.into(),
            label: label.into(),
            authority,
            private: PRIVATE.contains(&method.name()),
            body: Zeroizing::new(body.to_string()),
            issue: String::new(),
            made: moment(),
            outdated: false,
            confirmed: false,
            place: Place::Any,
        })
    }

    pub fn value(&self) -> Result<Value, Failure> {
        serde_json::from_str(&self.body)
            .map_err(|_| Failure::Invalid("This saved action is damaged.".into()))
    }

    /// Whether it's only in memory, so nothing brings it back once forgotten.
    pub fn unsaved(&self) -> bool {
        self.private
    }

    /// The exact JSON that every attempt sends.
    pub fn body(&self) -> &str {
        &self.body
    }
}

fn moment() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos() as u64);
    let next = |last: u64| Some(now.max(last + 1));
    LAST.try_update(Ordering::SeqCst, Ordering::SeqCst, next)
        .map_or(now, |last| now.max(last + 1))
}

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Prepared({} {})", self.method, self.request_id)
    }
}

/// Unresolved commands for one server and one client identity.
#[derive(Clone)]
pub struct Outbox(Option<PathBuf>);

/// An empty file that only this user can read.
fn private(path: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

impl Outbox {
    /// `scope` names the device and client. Another identity never sees these.
    pub fn open(root: &Path, scope: &str) -> Result<Self, Failure> {
        let dir = root.join("outbox").join(hex(scope));
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|_| Failure::Invalid("Can’t save actions before sending them.".into()))?;
        Ok(Self(Some(dir)))
    }

    /// Keeps nothing on disk. For simulations and tests.
    pub fn memory() -> Self {
        Self(None)
    }

    pub(crate) fn save(&self, item: &Prepared) -> Result<(), Failure> {
        let (Some(dir), false) = (&self.0, item.private) else {
            return Ok(());
        };
        let failed = |_| Failure::Invalid("Can’t save this action, so it wasn’t sent.".into());
        let path = dir.join(hex(&item.request_id));
        let part = path.with_extension("part");
        let mut file = private(&part).map_err(failed)?;
        file.write_all(&serde_json::to_vec(item).map_err(|e| failed(e.into()))?)
            .map_err(failed)?;
        file.sync_all().map_err(failed)?;
        fs::rename(part, path).map_err(failed)
    }

    /// Bring back a command whose answer came when nothing could show it.
    pub fn keep(&self, item: &Prepared) {
        let mut item = item.clone();
        let mut known = self.unresolved().into_iter();
        // A newer choice may have been confirmed in the meantime.
        item.outdated |= known.any(|old| old.request_id == item.request_id && old.outdated);
        // Without it the work is still done, only not shown.
        self.save(&item).ok();
    }

    /// Save what's now known about a command that's already here.
    pub fn update(&self, item: &Prepared) {
        if self.holds(&item.request_id) {
            // The app remembers it too, until it reconnects.
            self.save(item).ok();
        }
    }

    /// How often each project's tokens were replaced.
    pub(crate) fn renewals(&self) -> HashMap<String, u32> {
        let path = self.0.as_ref().map(|dir| dir.join("renewals.json"));
        path.and_then(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
            .unwrap_or_default()
    }

    /// The app may have reconnected and saved newer counts since this
    /// connection read them, so none ever goes down.
    pub(crate) fn save_renewals(&self, renewals: &HashMap<String, u32>) {
        let mut all = self.renewals();
        for (project, count) in renewals {
            let saved = all.entry(project.clone()).or_default();
            *saved = (*saved).max(*count);
        }
        if let (Some(dir), Ok(bytes)) = (&self.0, serde_json::to_vec(&all)) {
            // Losing this only means asking for access once more.
            private(&dir.join("renewals.json"))
                .and_then(|mut file| file.write_all(&bytes))
                .ok();
        }
    }

    pub(crate) fn holds(&self, request_id: &str) -> bool {
        self.0
            .as_ref()
            .is_some_and(|dir| dir.join(hex(request_id)).exists())
    }

    /// The outcome is known, or the person chose to stop tracking it.
    pub fn resolve(&self, request_id: &str) {
        if let Some(dir) = &self.0 {
            fs::remove_file(dir.join(hex(request_id))).ok();
        }
    }

    /// Commands left by a lost reply or an earlier launch.
    pub fn unresolved(&self) -> Vec<Prepared> {
        let Some(entries) = self.0.as_ref().and_then(|dir| fs::read_dir(dir).ok()) else {
            return vec![];
        };
        let mut items: Vec<_> = entries
            .flatten()
            .filter(|entry| entry.path().extension().is_none())
            .filter_map(|entry| {
                serde_json::from_slice::<Prepared>(&fs::read(entry.path()).ok()?).ok()
            })
            .collect();
        items.sort_by_key(|item| item.made);
        items
    }
}

pub(crate) fn hex(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_code_protocol::{Access, StartTurn, methods::TURN_START};

    fn turn(prompt: &str) -> Prepared {
        let input = StartTurn {
            request_id: "r1".into(),
            thread_id: "t1".into(),
            access: Some(Access::None),
            expected_head_turn_id: Some("u1".into()),
            prompt: prompt.into(),
            attachment_ids: vec![],
        };
        Prepared::new(TURN_START, &input, Authority::Owner, "Send message").unwrap()
    }

    #[test]
    fn a_saved_command_keeps_its_exact_body() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = Outbox::open(dir.path(), "device/owner").unwrap();
        let item = turn("naïve “quotes”\n🎄");
        assert!(item.body().contains(r#""access":"none""#));
        outbox.save(&item).unwrap();
        let [saved] = &outbox.unresolved()[..] else {
            panic!("one entry")
        };
        assert_eq!(saved.body(), item.body());
        assert_eq!(saved.value().unwrap().to_string(), item.body());
        assert!(
            Outbox::open(dir.path(), "device/other")
                .unwrap()
                .unresolved()
                .is_empty()
        );
        outbox.resolve("r1");
        assert!(outbox.unresolved().is_empty());
    }

    #[test]
    fn saved_commands_are_private_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let outbox = Outbox::open(dir.path(), "d").unwrap();
        outbox.save(&turn("x")).unwrap();
        let file = fs::read_dir(outbox.0.as_ref().unwrap())
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
}
