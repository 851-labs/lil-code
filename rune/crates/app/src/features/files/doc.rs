//! The open file: reading, editing, saving, conflicts and the watch.
//!
//! A save names the version its edits started from. When the disk moved on,
//! the person's text stays and the new text waits beside it in [`Disk`].

use super::{Checkout, State, Timer, arm, browse, halt, ready, search::Spot};
use crate::{
    App,
    app::{Confirm, Unresolved},
    ui::visible,
};
use lil_rune_core::{
    Failure, Gate, fresh_id,
    protocol::{
        FileSaved, ReadFile, WatchFile, WriteFile,
        methods::{FILE_READ, FILE_WATCH, FILE_WRITE},
    },
};
use rune::TextEdit;
use rune_kit::{
    diff::{DiffState, FileDiff},
    syntax::lang_for_path,
};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

/// The API's limit for reading and writing one file.
pub const LIMIT: usize = 256 * 1024;

/// `file.watch` answers at once, so this pace is what keeps it from spinning.
const PACE: Duration = Duration::from_secs(2);
const SLOWEST: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Text {
    text: String,
    version: String,
}

#[derive(Deserialize)]
struct Seen {
    exists: bool,
    changed: bool,
}

/// What the panel can show for the file.
#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Loading,
    Text,
    Missing,
    TooLarge,
    /// Not UTF-8, or it has NUL bytes.
    Binary,
    Failed(Failure),
}

/// How the disk differs from what the edits started from.
#[derive(Clone, Debug, PartialEq)]
pub enum Disk {
    Changed {
        text: String,
        version: String,
    },
    Deleted,
    /// It's no longer something this app can read.
    Unreadable(Failure),
}

pub struct Compare {
    /// Identifies the texts, so a slow diff of older ones is dropped.
    seq: u64,
    /// Whether [`Sheet`] holds this comparison yet.
    pub ready: bool,
    /// The first line on disk with characters that don't show.
    pub hidden: Option<usize>,
}

/// The comparison on screen. The view needs it to exist at all times.
pub struct Sheet(pub DiffState);

impl Default for Sheet {
    fn default() -> Self {
        Self(DiffState::new(vec![]))
    }
}

pub struct Doc {
    /// Which opening this is. Late replies for another one are dropped.
    pub mount: u64,
    pub path: String,
    pub language: Option<&'static str>,
    pub view: View,
    pub edit: TextEdit,
    /// The text the edits started from.
    base: String,
    /// The revision of `base`. Every save sends it.
    version: String,
    /// The last revision seen on disk, for the watch.
    seen: Option<String>,
    /// The file ends its lines with CRLF. The editor uses LF.
    crlf: bool,
    pub disk: Option<Disk>,
    pub compare: Option<Compare>,
    /// The request ID of the save in progress.
    saving: Option<String>,
    pub failure: Option<Failure>,
    /// A save whose outcome isn't known.
    unsure: Option<String>,
    /// The connection ended since, so [`track`] has to look for that save.
    away: bool,
    /// This connection can't see that save, so only the person settles it.
    alone: bool,
    /// Whether the disk was read after that save. Until then nothing is known.
    pub looked: bool,
    /// The first line with characters that hide or change direction.
    pub hidden: Option<usize>,
    spot: Option<Spot>,
}

/// One read and one watch at a time, for the open file.
#[derive(Default)]
pub struct Reads {
    read: Gate,
    watch: Gate,
    timer: Option<Timer>,
    misses: u32,
}

impl Reads {
    /// The file or checkout changed. Late replies are dropped.
    pub fn reset(&mut self) {
        self.read.reset();
        self.watch.reset();
        self.timer = None;
        self.misses = 0;
    }

    pub fn reading(&self) -> bool {
        self.read.busy()
    }

    /// Whether a poll is scheduled or on its way.
    #[cfg(test)]
    pub fn watching(&self) -> bool {
        self.timer.is_some() || self.watch.busy()
    }
}

impl Doc {
    fn new(mount: u64, path: String) -> Self {
        Self {
            mount,
            language: lang_for_path(&path),
            path,
            view: View::Loading,
            edit: TextEdit::new(""),
            base: String::new(),
            version: String::new(),
            seen: None,
            crlf: false,
            disk: None,
            compare: None,
            saving: None,
            failure: None,
            unsure: None,
            away: false,
            alone: false,
            looked: false,
            hidden: None,
            spot: None,
        }
    }

    /// The file's name for a person. The repository chose it.
    pub fn title(&self) -> String {
        visible(browse::name(&self.path))
    }

    /// The folder it's in, for a person. `None` at the top.
    pub fn folder(&self) -> Option<String> {
        self.path.rsplit_once('/').map(|(dir, _)| visible(dir))
    }

    pub fn dirty(&self) -> bool {
        self.view == View::Text && self.edit.text != self.base
    }

    #[cfg(test)]
    pub fn pretend_saving(&mut self, saving: bool) {
        self.saving = saving.then(|| "pretend".into());
    }

    pub fn saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Whether dropping it would lose something only this window knows.
    pub fn held(&self) -> bool {
        self.dirty() || self.saving() || self.unsure.is_some()
    }

    /// The connection ended. Keep the edits and what they started from, and
    /// drop the rest. Returns whether there's anything to keep.
    pub fn part(&mut self) -> bool {
        if let Some(id) = self.saving.take() {
            // Its reply can't arrive any more.
            self.unsure = Some(id);
            self.alone = false;
        }
        self.away = true;
        self.looked = false;
        self.disk = None;
        self.compare = None;
        self.failure = None;
        self.spot = None;
        // Look for changes since the text these edits started from.
        self.seen = Some(self.version.clone());
        self.held()
    }

    /// Look for hidden characters again after the text changed.
    pub fn scan(&mut self) {
        self.hidden = hidden(&self.edit.text);
    }

    /// Whether an earlier save still has to be looked at by the person.
    pub fn unsure(&self, app: &App) -> bool {
        let unsure = self.unsure.as_ref();
        unsure.is_some_and(|id| self.away || self.alone || listed(&app.unresolved, id))
    }

    /// The editor's text with the file's own line endings.
    fn bytes(&self) -> String {
        if self.crlf {
            self.edit.text.replace('\n', "\r\n")
        } else {
            self.edit.text.clone()
        }
    }

    /// Start over from text read from the disk.
    fn adopt(&mut self, text: String, version: String) {
        let (anchor, focus) = (self.edit.anchor, self.edit.focus);
        let first = self.view != View::Text;
        self.edit.replace_text(text.clone());
        // The model moves this to a character boundary.
        let last = self.edit.text.len();
        if first {
            self.edit.set_selection(0, 0);
        } else {
            self.edit.set_selection(anchor.min(last), focus.min(last));
        }
        self.base = text;
        self.version = version;
        self.view = View::Text;
        self.disk = None;
        self.compare = None;
        self.failure = None;
        self.scan();
        self.jump();
    }

    /// Select the match that opened this file.
    fn jump(&mut self) {
        if self.view != View::Text {
            return;
        }
        let Some(spot) = self.spot.take() else { return };
        let text = &self.edit.text;
        let mut start = 0;
        for line in text.split_inclusive('\n').take(spot.line - 1) {
            start += line.len();
        }
        let at = |count: usize| {
            let mut rest = text[start..].char_indices();
            rest.nth(count).map_or(text.len(), |(i, _)| start + i)
        };
        let (from, to) = (at(spot.column - 1), at(spot.column - 1 + spot.length));
        self.edit.set_selection(from, to);
        // Focus is what scrolls the caret into view.
        self.edit.focused = true;
    }
}

fn listed(unresolved: &[Unresolved], id: &str) -> bool {
    unresolved.iter().any(|entry| entry.item.request_id == id)
}

/// Follow what the app knows about unconfirmed saves. The recovery list
/// settles them, except after a gap: a connection with another token starts
/// its own list, and a save missing from that one is still unconfirmed.
pub fn track(app: &mut App) {
    if app.api.is_none() {
        return;
    }
    let state = &mut app.features.files;
    for doc in state.doc.iter_mut().chain(state.parked.values_mut()) {
        let away = std::mem::take(&mut doc.away);
        if let Some(id) = &doc.unsure
            && !listed(&app.unresolved, id)
        {
            if away {
                doc.alone = true;
            } else if !doc.alone {
                doc.unsure = None;
            }
        }
    }
}

/// The first line, from one, that [`visible`] would spell out.
fn hidden(text: &str) -> Option<usize> {
    // This runs on every edit, and most lines are plain.
    let plain = |line: &str| line.bytes().all(|b| matches!(b, b'\t' | b' '..=b'~'));
    let mut lines = text.lines();
    let line = lines.position(|line| !plain(line) && visible(line) != line);
    line.map(|index| index + 1)
}

/// Lines in the editor use LF. Mixed endings stay exactly as they are.
fn unix(text: String) -> (String, bool) {
    let all = text.matches('\n').count();
    if all > 0 && text.matches("\r\n").count() == all {
        (text.replace("\r\n", "\n"), true)
    } else {
        (text, false)
    }
}

// Opening and closing

/// Open a file, asking first if that would lose edits.
pub fn open(app: &mut App, path: String, size: Option<u64>, spot: Option<Spot>) {
    let mount = app.features.files.tick();
    if let Some(doc) = &mut app.features.files.doc
        && doc.path == path
        && doc.view == View::Text
    {
        if spot.is_some() {
            doc.spot = spot;
            doc.compare = None;
            doc.jump();
        }
        return;
    }
    leave(app, move |app| {
        let unsure = pending_save(app, &path);
        let state = &mut app.features.files;
        state.reads.reset();
        let mut doc = Doc::new(mount, path);
        doc.spot = spot;
        doc.unsure = unsure;
        let large = size.is_some_and(|size| size > LIMIT as u64);
        if large {
            doc.view = View::TooLarge;
        }
        state.doc = Some(doc);
        if !large {
            read(app);
        }
    });
}

pub fn close(app: &mut App) {
    leave(app, |app| {
        let state = &mut app.features.files;
        state.reads.reset();
        state.doc = None;
        let list = if state.search.active() {
            "files-hits"
        } else {
            "files-tree"
        };
        app.focus = Some(list.into());
    });
}

/// Do something that drops the open file, after a warning if it has edits.
fn leave(app: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let Some(doc) = app.features.files.doc.as_ref().filter(|doc| doc.dirty()) else {
        return then(app);
    };
    let last = doc.last_copy();
    let known = last.is_some();
    let body = last.unwrap_or_else(|| {
        format!(
            "Your edits to {} aren’t saved. Cancel to go back and save them.",
            doc.title()
        )
    });
    app.ask(Confirm {
        title: "Discard unsaved edits?".into(),
        body,
        action: "Discard edits".into(),
        danger: true,
        run: Box::new(move |app| {
            if !known && newly_gone(app) {
                return leave(app, then);
            }
            then(app);
        }),
    });
}

/// Whether the open file went away on disk, so that its text is the last copy.
fn newly_gone(app: &App) -> bool {
    let doc = app.features.files.doc.as_ref();
    doc.is_some_and(|doc| doc.dirty() && doc.last_copy().is_some())
}

/// A save of this file from earlier, perhaps before a restart, that nobody
/// has checked yet.
fn pending_save(app: &App, path: &str) -> Option<String> {
    let checkout = app.features.files.checkout.as_ref()?;
    let saves = app
        .unresolved
        .iter()
        .filter(|entry| entry.item.method == FILE_WRITE.name());
    let found = saves.rev().find(|entry| {
        let body: Value = serde_json::from_str(entry.item.body()).unwrap_or_default();
        body["path"] == path
            && body["projectId"] == checkout.project.as_str()
            && body["threadId"].as_str() == checkout.thread.as_deref()
    })?;
    Some(found.item.request_id.clone())
}

// Reading

/// Look again, because the person asked or something changed.
pub fn check(app: &mut App) {
    let Some(doc) = &app.features.files.doc else {
        return;
    };
    match doc.view {
        View::Text | View::Missing => look(app),
        View::TooLarge => {}
        View::Loading | View::Binary | View::Failed(_) => read(app),
    }
}

pub fn read(app: &mut App) {
    if !ready(app) {
        return;
    }
    let state = &mut app.features.files;
    let (Some(checkout), Some(doc)) = (state.checkout.clone(), &state.doc) else {
        return;
    };
    let input = ReadFile {
        project_id: checkout.project.clone(),
        thread_id: checkout.thread,
        path: doc.path.clone(),
    };
    let Some(ticket) = state.reads.read.begin() else {
        return;
    };
    app.load(
        FILE_READ,
        input,
        Some(&checkout.project),
        move |app, result: Result<Text, Failure>| {
            let Some(again) = app.features.files.reads.read.finish(ticket) else {
                return;
            };
            match result {
                Ok(text) => arrived(app, text),
                Err(failure) => unreadable(app, failure),
            }
            if again {
                read(app);
            } else {
                watch(app);
            }
        },
    );
}

fn arrived(app: &mut App, read: Text) {
    let Some(doc) = &mut app.features.files.doc else {
        return;
    };
    doc.looked = true;
    doc.seen = Some(read.version.clone());
    let (text, crlf) = unix(read.text);
    let fresh = doc.view != View::Text;
    if !fresh && text == doc.base {
        // Same text, perhaps a new inode or time. The edits still fit.
        doc.version = read.version;
        doc.crlf = crlf;
        doc.disk = None;
        doc.compare = None;
    } else if !doc.dirty() || doc.edit.text == text {
        doc.crlf = crlf;
        let failure = doc.failure.take();
        if doc.edit.text == text && !fresh {
            // The disk already has this text. Keep the undo history.
            doc.base = text;
            doc.version = read.version;
            doc.disk = None;
            doc.compare = None;
        } else {
            doc.adopt(text, read.version);
        }
        // An unconfirmed save still needs the person, even if it looks done.
        doc.failure = failure.filter(|_| doc.unsure.is_some());
    } else {
        let disk = Disk::Changed {
            text,
            version: read.version,
        };
        doc.crlf = crlf;
        let comparing = doc.compare.is_some() && doc.disk.as_ref() != Some(&disk);
        doc.disk = Some(disk);
        if comparing {
            diff(app);
        }
    }
}

fn unreadable(app: &mut App, failure: Failure) {
    if halt(app, &failure) {
        return;
    }
    let Some(doc) = &mut app.features.files.doc else {
        return;
    };
    let editing = doc.dirty();
    // Nothing is known about the file, or it changed while being read. The
    // watch tries again.
    if doc.view == View::Text && (failure.code().is_none() || failure.is("file_changed")) {
        return;
    }
    doc.looked = true;
    if failure.is("not_found") {
        doc.seen = None;
        doc.compare = None;
        if editing {
            doc.disk = Some(Disk::Deleted);
        } else {
            doc.view = View::Missing;
        }
    } else if editing {
        doc.compare = None;
        doc.disk = Some(Disk::Unreadable(failure));
    } else {
        doc.view = why(failure);
    }
}

/// The server refuses files it can't show as `invalid_params`. Only its fixed
/// message says which rule applied, so anything unfamiliar keeps its words.
fn why(failure: Failure) -> View {
    match &failure {
        Failure::Rejected { code, message, .. } if code == "invalid_params" => {
            if message.contains("256 KiB") {
                View::TooLarge
            } else if message.contains("UTF-8") {
                View::Binary
            } else {
                View::Failed(failure)
            }
        }
        _ => View::Failed(failure),
    }
}

// Watching

pub fn unwatch(app: &mut App) {
    let reads = &mut app.features.files.reads;
    reads.watch.reset();
    reads.timer = None;
}

/// Schedule the next poll, unless one is scheduled or on its way.
pub fn watch(app: &mut App) {
    let reads = &app.features.files.reads;
    if reads.timer.is_some() || reads.watch.busy() || !watchable(app) {
        return;
    }
    let wait = PACE
        .saturating_mul(1 << app.features.files.reads.misses.min(5))
        .min(SLOWEST);
    arm(app, |state: &mut State| &mut state.reads.timer, wait, look);
}

fn watchable(app: &App) -> bool {
    // Without the stream the server may be gone. A reconnect starts it again.
    let doc = app.features.files.doc.as_ref();
    app.live && ready(app) && doc.is_some_and(|doc| matches!(doc.view, View::Text | View::Missing))
}

/// Compare the file with the last version seen.
fn look(app: &mut App) {
    track(app);
    if !watchable(app) {
        return;
    }
    let state = &mut app.features.files;
    let (Some(checkout), Some(doc)) = (state.checkout.clone(), &state.doc) else {
        return;
    };
    state.reads.timer = None;
    if doc.saving() {
        // The save itself changes the file. Its reply has the new version.
        return watch(app);
    }
    if doc.unsure.is_some() && !doc.looked {
        // Comparing versions can't show what an unclear save left behind.
        return read(app);
    }
    let missing = doc.view == View::Missing;
    let input = WatchFile {
        project_id: checkout.project.clone(),
        thread_id: checkout.thread,
        path: doc.path.clone(),
        version: doc.seen.clone(),
    };
    let Some(ticket) = state.reads.watch.begin() else {
        return;
    };
    app.load(
        FILE_WATCH,
        input,
        Some(&checkout.project),
        move |app, result: Result<Seen, Failure>| {
            let reads = &mut app.features.files.reads;
            if reads.watch.finish(ticket).is_none() {
                return;
            }
            match result {
                Ok(seen) => {
                    reads.misses = 0;
                    if seen.changed || (missing && seen.exists) {
                        read(app);
                    }
                }
                Err(failure) => {
                    reads.misses += 1;
                    if halt(app, &failure) {
                        return;
                    }
                    if failure.code().is_some() {
                        // It exists but can't be compared. A read says why.
                        read(app);
                    }
                }
            }
            watch(app);
        },
    );
}

// Saving

/// Save, or show what changed if the disk has something else now.
pub fn save(app: &mut App) {
    let Some(doc) = app.features.files.doc.as_ref() else {
        return;
    };
    if app.features.files.halted.is_some() {
        return;
    }
    if !doc.dirty() || doc.saving() || doc.compare.is_some() || doc.unsure(app) || !can_write(app) {
        return;
    }
    match doc.disk {
        Some(Disk::Changed { .. }) => compare(app),
        // There's nothing to replace, and the API doesn't create files.
        Some(_) => {}
        None => send(app),
    }
}

pub fn can_write(app: &App) -> bool {
    let checkout = app.features.files.checkout.as_ref();
    checkout.is_some_and(|checkout| app.allows(FILE_WRITE, Some(&checkout.project)))
}

fn send(app: &mut App) {
    let state = &mut app.features.files;
    let (Some(checkout), Some(doc)) = (state.checkout.clone(), &mut state.doc) else {
        return;
    };
    let text = doc.bytes();
    let refused = if text.len() > LIMIT {
        Some("A file can hold up to 256 KiB. Remove some text, then save again.")
    } else if text.contains('\0') {
        Some("This text has a NUL character, which can’t be saved. Remove it, then save again.")
    } else {
        None
    };
    if let Some(words) = refused {
        doc.failure = Some(Failure::Invalid(words.into()));
        return;
    }
    let sent = doc.edit.text.clone();
    let request_id = fresh_id();
    let input = WriteFile {
        request_id: request_id.clone(),
        project_id: checkout.project.clone(),
        thread_id: checkout.thread.clone(),
        path: doc.path.clone(),
        version: doc.version.clone(),
        text,
    };
    doc.failure = None;
    doc.saving = Some(request_id.clone());
    let (mount, label) = (doc.mount, format!("Save {}", visible(&doc.path)));
    // A reply that started before this save would describe the old file.
    state.reads.reset();
    let project = checkout.project.clone();
    app.send(
        FILE_WRITE,
        input,
        Some(&project),
        label,
        move |app, result| saved(app, &checkout, mount, sent, request_id, result),
    );
}

pub fn saved(
    app: &mut App,
    checkout: &Checkout,
    mount: u64,
    sent: String,
    request_id: String,
    result: Result<FileSaved, Failure>,
) {
    let state = &mut app.features.files;
    let here = state.doc.as_ref().is_some_and(|doc| doc.mount == mount);
    let doc = if here {
        state.doc.as_mut()
    } else {
        state
            .parked
            .get_mut(checkout)
            .filter(|doc| doc.mount == mount)
    };
    let Some(doc) = doc else {
        // It was closed meanwhile. An uncertain save is in the recovery list.
        if let Err(failure) = result {
            app.missed("A file you closed wasn’t saved", &failure);
        }
        return;
    };
    doc.saving = None;
    match result {
        Ok(saved) => {
            doc.base = sent;
            doc.seen = Some(saved.version.clone());
            doc.version = saved.version;
            doc.disk = None;
            if here {
                watch(app);
            }
        }
        Err(failure) => {
            if failure.uncertain() {
                doc.unsure = Some(request_id);
                doc.alone = false;
                doc.looked = false;
            }
            doc.failure = Some(failure.clone());
            // Every other outcome is about the file as it is now.
            if here && !halt(app, &failure) {
                read(app);
            }
        }
    }
}

/// The person looked at the file and any backup after an unclear save.
pub fn checked(app: &mut App) {
    let Some(doc) = &mut app.features.files.doc else {
        return;
    };
    doc.failure = None;
    doc.alone = false;
    if let Some(id) = doc.unsure.take() {
        app.dismiss(&id);
    }
    app.focus = app.features.files.doc.as_ref().map(Doc::editor);
    read(app);
}

impl Doc {
    /// The key of its editor.
    pub fn editor(&self) -> String {
        format!("files-editor-{}", self.mount)
    }

    /// What to say before dropping the text when the disk has no other copy.
    fn last_copy(&self) -> Option<String> {
        let name = self.title();
        let gone = match &self.disk {
            Some(Disk::Deleted) => format!("{name} was deleted, so this is the only copy"),
            Some(Disk::Unreadable(_)) => {
                format!("{name} can’t be read any more, so this may be the only copy")
            }
            Some(Disk::Changed { .. }) | None => return None,
        };
        Some(format!(
            "{gone} of its text. It can’t be brought back. To keep it, cancel and copy it first."
        ))
    }
}

/// Go back to the text the edits started from.
pub fn revert(app: &mut App) {
    let Some(doc) = app.features.files.doc.as_ref().filter(|doc| doc.dirty()) else {
        return;
    };
    let (mount, name) = (doc.mount, doc.title());
    let last = doc.last_copy();
    let known = last.is_some();
    let body = last.unwrap_or_else(|| format!("{name} goes back to the text on disk."));
    app.ask(Confirm {
        title: "Discard your edits?".into(),
        body,
        action: "Discard edits".into(),
        danger: true,
        run: Box::new(move |app| {
            // It went while the question was open, so ask again in new words.
            if !known && newly_gone(app) {
                return revert(app);
            }
            let doc = app.features.files.doc.as_mut();
            let Some(doc) = doc.filter(|doc| doc.mount == mount) else {
                return;
            };
            if doc.saving() {
                return app
                    .notify("The file is still being saved, so nothing was discarded. Try again.");
            }
            let mut next = doc.editor();
            match doc.disk.take() {
                Some(Disk::Changed { text, version }) => doc.adopt(text, version),
                other => {
                    let (base, version) = (doc.base.clone(), doc.version.clone());
                    doc.adopt(base, version);
                    if other.is_some() {
                        // It's gone or unreadable. Say which.
                        doc.view = View::Loading;
                        next = "files-close".into();
                    }
                }
            }
            app.focus = Some(next);
            read(app);
        }),
    });
}

// Comparing

/// Show how the person's text differs from the disk, because they asked.
pub fn compare(app: &mut App) {
    diff(app);
    let doc = app.features.files.doc.as_ref();
    if doc.is_some_and(|doc| doc.compare.is_some()) {
        app.focus = Some("files-keep".into());
    }
}

fn diff(app: &mut App) {
    let seq = app.features.files.tick();
    let Some(doc) = &mut app.features.files.doc else {
        return;
    };
    let Some(Disk::Changed { text, .. }) = &doc.disk else {
        return;
    };
    let (path, theirs, mine) = (visible(&doc.path), text.clone(), doc.edit.text.clone());
    doc.compare = Some(Compare {
        seq,
        ready: false,
        hidden: None,
    });
    // Large texts take a while to compare, so keep that off the window.
    let work = app
        .link
        .runtime()
        .spawn_blocking(move || (hidden(&theirs), FileDiff::from_texts(path, &theirs, &mine)));
    app.link.run(work, move |app, diff| {
        let state = &mut app.features.files;
        let open = state.doc.as_mut().and_then(|doc| doc.compare.as_mut());
        if let (Some(open), Ok((hidden, diff))) = (open.filter(|open| open.seq == seq), diff) {
            state.sheet = Sheet(DiffState::new(vec![diff]));
            open.ready = true;
            open.hidden = hidden;
        }
    });
}

pub fn keep_editing(app: &mut App) {
    if let Some(doc) = &mut app.features.files.doc {
        doc.compare = None;
        app.focus = Some(doc.editor());
    }
}

/// Save over the version the person just reviewed. The server still refuses
/// if the disk moved on again.
pub fn save_mine(app: &mut App) {
    let blocked = app.features.files.doc.as_ref().is_none_or(|doc| {
        doc.saving() || doc.unsure(app) || doc.compare.as_ref().is_none_or(|compare| !compare.ready)
    });
    if blocked || !can_write(app) {
        return;
    }
    let Some(doc) = &mut app.features.files.doc else {
        return;
    };
    let Some(Disk::Changed { text, version }) = doc.disk.take() else {
        return;
    };
    doc.base = text;
    doc.version = version;
    app.focus = Some(doc.editor());
    doc.compare = None;
    send(app);
}
