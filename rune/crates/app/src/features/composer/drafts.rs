//! Unsent words, files and choices. There is one draft per conversation and
//! one for a new conversation, kept in memory and in a private file for each
//! server. A draft is cleared only when the server confirms it was accepted.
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
    collections::{BTreeMap, BTreeSet},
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
    /// Seen in the app's recovery list. Leaving it settles this.
    #[serde(skip)]
    pub tracked: bool,
}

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
    /// Set once the message itself, not an upload, is on its way.
    pub message: Option<Pending>,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.edit.text.trim().is_empty() && self.files.is_empty()
    }

    /// The server has it. Keep the choices, and return access to none.
    /// Words written since then are a new draft and stay.
    pub fn sent(&mut self, text: &str) {
        self.pending = None;
        self.sending = None;
        self.failure = None;
        if self.edit.text != text {
            return;
        }
        self.edit.replace_text("");
        self.files.clear();
        self.access = Access::None;
        self.start.worktree = false;
        self.refused.clear();
    }

    fn save(&self) -> Saved {
        let words = |edit: &TextEdit| Some(edit.text.clone()).filter(|text| !text.is_empty());
        Saved {
            text: self.edit.text.clone(),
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

    fn restore(saved: Saved) -> Self {
        Self {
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
            pending: saved.pending,
            ..Self::default()
        }
    }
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
    queued: BTreeSet<String>,
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub struct Drafts {
    /// The device these belong to.
    server: Option<String>,
    path: Option<PathBuf>,
    /// Whether the saved file was read. Nothing is written before that.
    pub loaded: bool,
    pub new: Draft,
    pub threads: BTreeMap<String, Draft>,
    pub queued: BTreeSet<String>,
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

    /// The connection ended. Replies to anything in flight won't arrive.
    pub fn interrupt(&mut self) {
        for draft in std::iter::once(&mut self.new).chain(self.threads.values_mut()) {
            for file in &mut draft.files {
                file.progress = super::files::Progress::Idle;
            }
            if let Some(sending) = draft.sending.take()
                && sending.message.is_some()
            {
                draft.pending = sending.message;
            }
            if let Some(pending) = &mut draft.pending {
                pending.tracked = false;
            }
            draft.failure = None;
        }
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
        }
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
    let last = drafts.snapshot();
    let disk = drafts.disk.take();
    // The snapshot covers the old drafts, so dropping them needn't write.
    drafts.loaded = false;
    *drafts = Drafts::default();
    drafts.server = Some(server.clone());
    drafts.path = Some(path.clone());
    drafts.disk = disk;
    if let Some(write) = last {
        queue(app, move || {
            write().ok();
        });
    }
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
                Err(words) => {
                    drafts.fill(Book::default());
                    app.notify(words);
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
    queued.insert(id);
    while queued.len() > MAX_QUEUED {
        queued.pop_first();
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

fn read(path: &Path) -> Result<Book, String> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Book::default()),
        Err(_) => return Err("Saved drafts can’t be read.".into()),
    };
    serde_json::from_slice(&data).map_err(|_| {
        // Leave the damaged file for someone to look at.
        fs::rename(path, path.with_extension("damaged")).ok();
        "Saved drafts are damaged. The file was set aside.".into()
    })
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
