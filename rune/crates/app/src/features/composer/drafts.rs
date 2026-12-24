//! Unsent words, files and choices. There is one draft per conversation and
//! one for a new conversation, kept in memory and in a private file for each
//! server. A draft is cleared only when the server confirms it was accepted.
//! Edits to queued prompts and steers the agent may not have are kept too.
//!
//! Drafts belong to the server they were written for. Reconnecting to it
//! shows them again. Connecting anywhere else saves and unloads them first,
//! so one server's words never appear beside another's conversations.

use super::files::File;
use crate::App;
use lil_rune_core::{
    Failure,
    protocol::{Access, ReasoningEffort},
};
use rune::TextEdit;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

/// Long enough to group a burst of typing, short enough to lose little.
const DEBOUNCE: Duration = Duration::from_millis(400);
const MAX_QUEUED: usize = 256;

/// Which draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    New,
    Thread(String),
}

/// Choices that only a new conversation has.
#[derive(Clone, Default)]
pub struct Start {
    pub project: Option<String>,
    /// A paired device. `None` runs here.
    pub host: Option<String>,
    pub worktree: bool,
    pub base: TextEdit,
    pub agent: Option<String>,
    pub account: Option<String>,
    pub model: TextEdit,
    pub effort: Option<ReasoningEffort>,
}

/// A message that was sent but not confirmed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub request_id: String,
    pub label: String,
    /// What was sent, to notice edits made since.
    pub text: String,
    /// The uploads it carried. Files attached since aren't among them.
    #[serde(default)]
    pub files: Vec<String>,
    /// Seen in the app's recovery list. Leaving it settles this.
    #[serde(skip)]
    pub tracked: bool,
}

/// Between a message that came back and what was written meanwhile.
const GAP: &str = "\n\n";

#[derive(Clone, Default)]
pub struct Draft {
    pub edit: TextEdit,
    pub files: Vec<File>,
    pub access: Access,
    pub start: Start,
    pub pending: Option<Pending>,
    /// Uploading or sending now. Names the step and freezes the draft.
    pub sending: Option<Sending>,
    pub failure: Option<Failure>,
    /// Why the last files weren't attached.
    pub refused: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Sending {
    pub step: String,
    /// The words on their way. The box is empty for the next ones.
    pub text: String,
    /// Set once the message itself, not an upload, is on its way.
    pub message: Option<Pending>,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.whole().trim().is_empty() && self.files.is_empty()
    }

    /// The words on their way, then those written since.
    fn whole(&self) -> String {
        let since = &self.edit.text;
        match &self.sending {
            Some(sending) if since.trim().is_empty() => sending.text.clone(),
            Some(sending) if !sending.text.is_empty() => format!("{}{GAP}{since}", sending.text),
            _ => since.clone(),
        }
    }

    /// Take the words out of the box to send them.
    pub fn begin(&mut self) {
        let text = &self.edit.text;
        let text = text.strip_suffix(GAP).unwrap_or(text).to_owned();
        self.edit.replace_text("");
        self.sending = Some(Sending {
            step: "Sending…".into(),
            text,
            message: None,
        });
    }

    /// Nothing is on its way any more. Put the words back before those written
    /// since, and return the message if it had left.
    pub fn stop(&mut self) -> Option<Pending> {
        let whole = self.whole();
        let sending = self.sending.take()?;
        self.rewrite(whole);
        sending.message
    }

    /// Change what comes before the newest words. Whoever is typing goes on at
    /// the same place in them.
    fn rewrite(&mut self, text: String) {
        let back = |at: usize| self.edit.text.len().saturating_sub(at);
        let (anchor, focus) = (back(self.edit.anchor), back(self.edit.focus));
        let end = text.len();
        self.edit.replace_text(text);
        self.edit
            .set_selection(end.saturating_sub(anchor), end.saturating_sub(focus));
    }

    /// This message may have been sent, and its words are in the box. Start
    /// what's written next on a line of its own, to tell the two apart.
    pub fn doubt(&mut self, message: Pending) {
        if self.edit.text == message.text && !message.text.is_empty() {
            self.edit.replace_text(format!("{}{GAP}", message.text));
            self.edit.set_caret(self.edit.text.len());
        }
        self.pending = Some(message);
    }

    /// The message was refused, or a person checked it. Its words are an
    /// ordinary draft again.
    pub fn settle(&mut self) {
        self.failure = None;
        if let Some(message) = self.pending.take()
            && self.since(&message) == Some("")
        {
            self.edit.replace_text(message.text);
            self.edit.set_caret(self.edit.text.len());
        }
    }

    /// What was written after this message, if the box still begins with it.
    pub fn since(&self, message: &Pending) -> Option<&str> {
        let rest = self.edit.text.strip_prefix(&message.text)?;
        if rest.is_empty() || message.text.is_empty() {
            return Some(rest);
        }
        rest.strip_prefix(GAP)
    }

    /// The server has a message whose words may still be in the box. What was
    /// written after them stays. Returns false when the box holds something
    /// else by now.
    pub fn confirmed(&mut self, message: &Pending) -> bool {
        let since = self.since(message).map(str::to_owned);
        let ours = since.is_some();
        if let Some(since) = since {
            self.rewrite(since);
        }
        self.sent(message);
        ours
    }

    /// The server has this message. Keep the choices, and return access to
    /// none. Words written and files attached since then are a new draft.
    pub fn sent(&mut self, message: &Pending) {
        self.pending = None;
        self.sending = None;
        self.failure = None;
        self.files.retain(|file| {
            let id = file.uploaded.as_ref().map(|uploaded| &uploaded.id);
            id.is_none_or(|id| !message.files.contains(id))
        });
        self.access = Access::None;
        self.start.worktree = false;
        if self.is_empty() {
            self.refused.clear();
        }
    }

    fn save(&self) -> Saved {
        let words = |edit: &TextEdit| Some(edit.text.clone()).filter(|text| !text.is_empty());
        Saved {
            text: self.whole(),
            files: self.files.clone(),
            access: self.access,
            project: self.start.project.clone(),
            host: self.start.host.clone(),
            worktree: self.start.worktree,
            base: words(&self.start.base),
            agent: self.start.agent.clone(),
            account: self.start.account.clone(),
            model: words(&self.start.model),
            effort: self.start.effort,
            // A crash during the request leaves the same doubt as a lost reply.
            pending: self
                .sending
                .as_ref()
                .and_then(|sending| sending.message.clone())
                .or_else(|| self.pending.clone()),
        }
    }

    fn restore(mut saved: Saved) -> Self {
        let pending = saved.pending.take();
        let mut draft = Self {
            edit: TextEdit::new(saved.text),
            files: saved.files,
            access: saved.access,
            start: Start {
                project: saved.project,
                host: saved.host,
                worktree: saved.worktree,
                base: TextEdit::new(saved.base.unwrap_or_default()),
                agent: saved.agent,
                account: saved.account,
                model: TextEdit::new(saved.model.unwrap_or_default()),
                effort: saved.effort,
            },
            ..Self::default()
        };
        if let Some(pending) = pending {
            draft.doubt(pending);
        }
        draft
    }
}

/// A changed copy of a queued prompt, kept until the queue has it or the
/// person drops it.
#[derive(Clone, Default)]
pub struct Edit {
    pub edit: TextEdit,
    /// The person changed it. Until then it only repeats the server's words.
    pub typed: bool,
    /// A save was sent, or may have been before a relaunch. Finding the same
    /// words in the queue settles it.
    pub maybe_saved: bool,
    /// The last save's request, while its outcome isn't known.
    pub request: Option<String>,
    /// The words in the queue that this started from.
    pub from: String,
    /// The words last saved from here, so finding them there is no surprise.
    pub sent: Option<String>,
}

impl Edit {
    /// Whether someone else changed the prompt since this edit began.
    pub fn outdated(&self, now: &str) -> bool {
        self.from != now && self.sent.as_deref() != Some(now)
    }
}

/// A steer the server took. Its words stay until the agent has them, because
/// taking one isn't delivering it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Steer {
    pub id: String,
    pub text: String,
    /// The server was asked about it since.
    #[serde(skip)]
    pub checked: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    text: String,
    files: Vec<File>,
    access: Access,
    project: Option<String>,
    host: Option<String>,
    worktree: bool,
    base: Option<String>,
    agent: Option<String>,
    account: Option<String>,
    model: Option<String>,
    effort: Option<ReasoningEffort>,
    pending: Option<Pending>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Book {
    new: Saved,
    threads: BTreeMap<String, Saved>,
    /// Prompts this app queued. Only their sender or the owner may change
    /// them, and the server doesn't say who sent one.
    queued: Vec<String>,
    /// By conversation, then by queued prompt.
    edits: BTreeMap<String, BTreeMap<String, String>>,
    /// The words each of those started from.
    originals: BTreeMap<String, BTreeMap<String, String>>,
    /// The words last saved from each, to know them again in the queue.
    sent: BTreeMap<String, BTreeMap<String, String>>,
    steers: BTreeMap<String, Vec<Steer>>,
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub struct Drafts {
    /// The device these belong to.
    pub server: Option<String>,
    path: Option<PathBuf>,
    /// Whether the saved file was read. Nothing is written before that.
    pub loaded: bool,
    pub new: Draft,
    pub threads: BTreeMap<String, Draft>,
    pub queued: Vec<String>,
    /// By conversation, then by queued prompt.
    pub edits: BTreeMap<String, BTreeMap<String, Edit>>,
    pub steers: BTreeMap<String, Vec<Steer>>,
    /// Counts changes. The file holds the one in `written`.
    revision: u64,
    written: Arc<Mutex<u64>>,
    timer: bool,
    /// Why drafts aren't being saved, for the person to see.
    pub problem: Option<String>,
    /// Disk work, strictly in order.
    disk: Option<tokio::sync::mpsc::UnboundedSender<Job>>,
}

impl Drafts {
    pub fn get(&self, place: &Place) -> Option<&Draft> {
        match place {
            Place::New => Some(&self.new),
            Place::Thread(id) => self.threads.get(id),
        }
    }

    pub fn at(&mut self, place: &Place) -> &mut Draft {
        match place {
            Place::New => &mut self.new,
            Place::Thread(id) => self.threads.entry(id.clone()).or_default(),
        }
    }

    /// The edit under way for a queued prompt.
    pub fn edit(&mut self, thread: &str, item: &str) -> Option<&mut Edit> {
        self.edits.get_mut(thread)?.get_mut(item)
    }

    pub fn drop_edit(&mut self, thread: &str, item: &str) -> Option<Edit> {
        let edits = self.edits.get_mut(thread)?;
        let edit = edits.remove(item);
        if edits.is_empty() {
            self.edits.remove(thread);
        }
        edit
    }

    /// Stop keeping the steers that match. Returns whether there were any.
    pub fn drop_steers(&mut self, thread: &str, matches: impl Fn(&Steer) -> bool) -> bool {
        let Some(steers) = self.steers.get_mut(thread) else {
            return false;
        };
        let before = steers.len();
        steers.retain(|steer| !matches(steer));
        let changed = steers.len() != before;
        if steers.is_empty() {
            self.steers.remove(thread);
        }
        changed
    }

    /// The connection ended. Replies to anything in flight won't arrive, and
    /// words that are only the server's go.
    pub fn interrupt(&mut self) {
        self.edits.retain(|_, edits| {
            edits.retain(|_, edit| edit.typed);
            !edits.is_empty()
        });
        for steer in self.steers.values_mut().flatten() {
            steer.checked = false;
        }
        for draft in std::iter::once(&mut self.new).chain(self.threads.values_mut()) {
            for file in &mut draft.files {
                file.progress = super::files::Progress::Idle;
            }
            if let Some(message) = draft.stop() {
                draft.doubt(message);
            }
            if let Some(pending) = &mut draft.pending {
                pending.tracked = false;
            }
            draft.failure = None;
        }
    }

    /// Words of every changed edit, by conversation and queued prompt.
    fn typed(
        &self,
        words: fn(&Edit) -> Option<&String>,
    ) -> BTreeMap<String, BTreeMap<String, String>> {
        let within = |edits: &BTreeMap<String, Edit>| {
            let typed = edits.iter().filter(|(_, edit)| edit.typed);
            typed
                .filter_map(|(item, edit)| Some((item.clone(), words(edit)?.clone())))
                .collect::<BTreeMap<_, _>>()
        };
        let all = self.edits.iter();
        all.map(|(id, edits)| (id.clone(), within(edits)))
            .filter(|(_, edits)| !edits.is_empty())
            .collect()
    }

    fn book(&self) -> Book {
        Book {
            new: self.new.save(),
            threads: self
                .threads
                .iter()
                .filter(|(_, draft)| {
                    !draft.is_empty() || draft.pending.is_some() || draft.sending.is_some()
                })
                .map(|(id, draft)| (id.clone(), draft.save()))
                .collect(),
            queued: self.queued.clone(),
            edits: self.typed(|edit| Some(&edit.edit.text)),
            originals: self.typed(|edit| Some(&edit.from)),
            sent: self.typed(|edit| edit.sent.as_ref()),
            steers: self.steers.clone(),
        }
    }

    /// Unload these, writing them first if the disk is behind. The disk worker
    /// stays, so a later read of the same file comes after that.
    pub fn leave(&mut self) {
        let last = self.snapshot();
        let disk = self.disk.take();
        // The snapshot covers these, so dropping them needn't write.
        self.loaded = false;
        *self = Self::default();
        self.disk = disk;
        if let (Some(write), Some(disk)) = (last, &self.disk) {
            disk.send(Box::new(move || {
                write().ok();
            }))
            .ok();
        }
    }

    /// What was typed and can't be found on disk again, in words.
    ///
    /// This writes on the calling thread. It runs when the window is about to
    /// close, which is the last chance to save and the time to say it failed.
    pub fn unsaved(&self) -> Vec<String> {
        let mut all = vec![];
        if !self.new.is_empty() {
            all.push("a message for a new conversation".to_owned());
        }
        match self.threads.values().filter(|d| !d.is_empty()).count() {
            0 => {}
            1 => all.push("a reply".into()),
            count => all.push(format!("{count} replies")),
        }
        let edits = self.edits.values().flat_map(BTreeMap::values);
        match edits.filter(|edit| edit.typed).count() {
            0 => {}
            1 => all.push("an edit to a queued prompt".into()),
            count => all.push(format!("{count} edits to queued prompts")),
        }
        if !self.steers.is_empty() {
            all.push("a steer the agent may not have".into());
        }
        let saved = all.is_empty() || self.snapshot().is_some_and(|write| write().is_ok());
        if saved { vec![] } else { all }
    }

    /// Everything needed to write the current drafts from another thread.
    fn snapshot(&self) -> Option<impl FnOnce() -> Result<(), String> + Send + 'static> {
        let path = self.path.clone().filter(|_| self.loaded)?;
        let (book, revision, written) = (self.book(), self.revision, self.written.clone());
        Some(move || {
            let mut written = written.lock().unwrap_or_else(PoisonError::into_inner);
            if *written >= revision {
                return Ok(());
            }
            write(&path, &book).map_err(|error| {
                format!(
                    "Drafts aren’t being saved on this device ({}).",
                    error.kind()
                )
            })?;
            *written = revision;
            Ok(())
        })
    }

    fn fill(&mut self, book: Book) {
        self.new = Draft::restore(book.new);
        self.threads = book
            .threads
            .into_iter()
            .map(|(id, saved)| (id, Draft::restore(saved)))
            .collect();
        self.queued = book.queued;
        let (mut originals, mut sent) = (book.originals, book.sent);
        self.edits = book
            .edits
            .into_iter()
            .map(|(id, edits)| {
                let mut from = originals.remove(&id).unwrap_or_default();
                let mut sent = sent.remove(&id).unwrap_or_default();
                let restore = |(item, words): (String, String)| {
                    let edit = Edit {
                        from: from.remove(&item).unwrap_or_default(),
                        sent: sent.remove(&item),
                        edit: TextEdit::new(words),
                        typed: true,
                        maybe_saved: true,
                        request: None,
                    };
                    (item, edit)
                };
                (id, edits.into_iter().map(restore).collect())
            })
            .collect();
        self.steers = book.steers;
        self.loaded = true;
    }
}

impl Drop for Drafts {
    /// The window is closing. Save the last moment of typing.
    fn drop(&mut self) {
        if let Some(write) = self.snapshot() {
            write().ok();
        }
    }
}

/// The connected server's drafts, once they're ready to edit.
pub fn current(app: &App) -> Option<&Drafts> {
    let drafts = &app.features.composer.drafts;
    let server = app.api.as_ref()?.device_id();
    (drafts.loaded && drafts.server.as_deref() == Some(server)).then_some(drafts)
}

/// Show the connected server's drafts, saving any other server's first.
pub fn open(app: &mut App) {
    let Some(server) = app.api.as_ref().map(|api| api.device_id().to_owned()) else {
        return;
    };
    let path = path(&app.data, &server);
    let drafts = &mut app.features.composer.drafts;
    if drafts.server.as_ref() == Some(&server) {
        return;
    }
    drafts.leave();
    drafts.server = Some(server.clone());
    drafts.path = Some(path.clone());
    let link = app.link.clone();
    queue(app, move || {
        let book = read(&path);
        link.post(move |app: &mut App| {
            let drafts = &mut app.features.composer.drafts;
            if drafts.server.as_ref() != Some(&server) {
                return;
            }
            match book {
                Ok(book) => drafts.fill(book),
                Err(trouble) => {
                    drafts.fill(Book::default());
                    if trouble.blocked {
                        // Writing now would destroy what couldn't be moved.
                        drafts.path = None;
                        drafts.problem = Some(trouble.words);
                    } else {
                        app.notify(trouble.words);
                    }
                }
            }
            super::settle(app);
            super::opened(app);
        });
    });
}

/// A draft changed.
pub fn touch(app: &mut App) {
    app.features.composer.drafts.revision += 1;
    save_soon(app);
}

fn save_soon(app: &mut App) {
    let drafts = &mut app.features.composer.drafts;
    if !drafts.loaded || std::mem::replace(&mut drafts.timer, true) {
        return;
    }
    // Created inside the task, where the runtime's clock is.
    let wait = async { tokio::time::sleep(DEBOUNCE).await };
    app.link.run(wait, |app: &mut App, ()| {
        app.features.composer.drafts.timer = false;
        save(app);
    });
}

pub fn save(app: &mut App) {
    let Some(write) = app.features.composer.drafts.snapshot() else {
        return;
    };
    let link = app.link.clone();
    queue(app, move || {
        let problem = write().err();
        link.post(move |app: &mut App| app.features.composer.drafts.problem = problem);
    });
}

/// Run disk work off the window's thread, one job at a time.
fn queue(app: &mut App, job: impl FnOnce() + Send + 'static) {
    let runtime = app.link.runtime().clone();
    let disk = app.features.composer.drafts.disk.get_or_insert_with(|| {
        let (send, mut jobs) = tokio::sync::mpsc::unbounded_channel::<Job>();
        runtime.spawn(async move {
            while let Some(job) = jobs.recv().await {
                tokio::task::spawn_blocking(job).await.ok();
            }
        });
        send
    });
    disk.send(Box::new(job)).ok();
}

/// Remember a prompt this app queued.
pub fn queued(app: &mut App, id: String) {
    let queued = &mut app.features.composer.drafts.queued;
    queued.retain(|known| *known != id);
    queued.push(id);
    // The oldest go first.
    while queued.len() > MAX_QUEUED {
        queued.remove(0);
    }
    touch(app);
}

/// A server names itself, so don't let that name choose a path.
pub fn path(data: &Path, server: &str) -> PathBuf {
    let mut name = String::new();
    for byte in server.bytes().take(100) {
        match byte {
            b'a'..=b'z' | b'0'..=b'9' | b'-' => name.push(byte.into()),
            _ => name.push_str(&format!("_{byte:02x}")),
        }
    }
    data.join("drafts").join(format!("{name}.json"))
}

/// Why saved drafts didn't load.
struct Trouble {
    words: String,
    /// The file is still in the way, so nothing may be written there.
    blocked: bool,
}

fn read(path: &Path) -> Result<Book, Trouble> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Book::default()),
        Err(_) => return Err(set_aside(path, "unreadable", "can’t be read")),
    };
    serde_json::from_slice(&data).map_err(|_| set_aside(path, "damaged", "are damaged"))
}

/// Move a file that can't be used to a free name, for someone to look at.
fn set_aside(path: &Path, kind: &str, what: &str) -> Trouble {
    let free = (1..100)
        .map(|n| match n {
            1 => path.with_extension(kind),
            _ => path.with_extension(format!("{kind}-{n}")),
        })
        .find(|to| fs::symlink_metadata(to).is_err());
    let moved = free.filter(|to| fs::rename(path, to).is_ok());
    let blocked = moved.is_none();
    let words = match moved {
        Some(to) => format!(
            "Your saved drafts {what}. The file was kept as {}.",
            to.display()
        ),
        None => format!(
            "Your saved drafts {what}, and the file couldn’t be moved. It’s untouched, so new drafts aren’t being saved."
        ),
    };
    Trouble { words, blocked }
}

fn write(path: &Path, book: &Book) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let part = path.with_extension("part");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)?;
    file.write_all(&serde_json::to_vec(book)?)?;
    file.sync_all()?;
    fs::rename(part, path)
}
