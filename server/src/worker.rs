//! Commit before publishing. Each worker is fenced by both thread and turn ID.
//! Dropping the HTTP connection never drops a job or answers an approval.
pub(crate) mod claude;
mod codex;
pub(crate) mod native_codex;
mod opencode;
use crate::{
    App, Change,
    db::Db,
    error::{Error, Result},
    git, queue, sandbox,
    threads::{now, set_status, stale},
    uid,
};
use anyhow::{Context, ensure};
use lil_code_protocol::*;
use serde_json::{Value, json};
use std::{
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Default)]
pub struct Providers {
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub opencode: Option<PathBuf>,
    pub gh: Option<PathBuf>,
    pub network: bool,
}
impl Providers {
    pub fn available(&self, agent: &str) -> bool {
        match agent {
            "fake" => true,
            "claude" => self.claude.is_some() && claude::NATIVE_LOGIN_SUPPORTED,
            "codex" => self.codex.is_some(),
            "opencode" => self.opencode.is_some(),
            _ => false,
        }
    }
}
pub struct Job {
    pub thread: Thread,
    pub prompt: String,
    pub image_urls: Vec<String>,
    pub root: PathBuf,
    pub folder: PathBuf,
    pub setup: bool,
    pub credential: Zeroizing<String>,
    pub native_login: bool,
    pub session: Option<String>,
}
struct Task {
    prompt: String,
    image_urls: Vec<String>,
    cwd: PathBuf,
    edit: bool,
    session: Option<String>,
    model: Option<String>,
    effort: Option<ReasoningEffort>,
    credential: Zeroizing<String>,
    native_login: bool,
}
enum Event {
    Text(String),
    Tool(String),
    Session(String),
}
#[derive(Debug)]
pub(crate) struct Interrupted;
impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Provider interrupted")
    }
}
impl std::error::Error for Interrupted {}

#[derive(Clone)]
pub(crate) struct Sink {
    pub(crate) app: Arc<App>,
    thread: Thread,
    folder: PathBuf,
}
impl Sink {
    pub(crate) fn current(&self, db: &Db) -> Result<(Thread, Turn)> {
        let t: Thread = db.get("thread", &self.thread.thread_id)?;
        if t.turn_id != self.thread.turn_id || t.owner_id != db.id() || !t.status.active() {
            return Err(stale());
        }
        let turn = db.get("turn", &t.turn_id)?;
        Ok((t, turn))
    }
    pub(crate) fn change(
        &self,
        op: impl FnOnce(&Db, &mut Thread, &mut Turn) -> Result<()>,
    ) -> Result<()> {
        let db = self.app.lock()?;
        let tx = db.conn.unchecked_transaction()?;
        let (mut t, mut turn) = self.current(&db)?;
        if t.status == Status::Stopping {
            return Err(stale());
        }
        op(&db, &mut t, &mut turn)?;
        tx.commit()?;
        self.app.notify(Change::Project(t.project_id));
        Ok(())
    }
    // Worktree creation can finish while the turn is stopping. Record that
    // completed filesystem change without reopening the turn for output.
    fn worktree_ready(&self, sha: String) -> Result<()> {
        let db = self.app.lock()?;
        let tx = db.conn.unchecked_transaction()?;
        let (mut thread, _) = self.current(&db)?;
        let id = &thread.thread_id;
        if !matches!(thread.location, Location::NewWorktree { .. })
            || thread.base_commit.is_some()
            || self.folder != db.profile.join("worktrees").join(id)
            || db.local::<PathBuf>("checkout", id)?.as_ref() != Some(&self.folder)
        {
            return Err(crate::threads::absent());
        }
        db.remember(
            "checkoutIdentity",
            id,
            &crate::threads::identity(&self.folder)?,
        )?;
        thread.base_commit = Some(sha);
        db.put("thread", id, &thread)?;
        tx.commit()?;
        self.app.notify(Change::Project(thread.project_id));
        Ok(())
    }
    fn complete(
        &self,
        status: Status,
        error: Option<String>,
        patch: &Patch,
        checkpoint: Option<&crate::restore::Checkpoint>,
    ) -> Result<()> {
        let db = self.app.lock()?;
        let tx = db.conn.unchecked_transaction()?;
        let (mut t, mut turn) = self.current(&db)?;
        let state = if t.status == Status::Stopping {
            Status::Cancelled
        } else {
            status
        };
        if state == Status::Failed {
            turn.error = error;
        }
        // Recheck links after diff generation, immediately before persistence.
        let hidden;
        let patch = if crate::protection::safe_patch(&db, patch)? {
            patch
        } else {
            hidden = crate::protection::unavailable(patch);
            &hidden
        };
        db.put("patch", &turn.turn_id, patch)?;
        if patch.available
            && let Some(checkpoint) = checkpoint
        {
            checkpoint.save(&db, &turn.turn_id)?;
        }
        db.conn.execute(
            "DELETE FROM private WHERE kind IN ('approval','decision','question','answer') AND id=?",
            [&turn.turn_id],
        )?;
        set_status(&db, &mut t, &mut turn, state)?;
        let advance = queue::settle(&db, &t)?;
        tx.commit()?;
        if advance {
            queue::advance(&self.app, &db, &t);
        }
        self.app.notify(Change::Project(t.project_id));
        Ok(())
    }
    async fn approve(self, action: Value) -> anyhow::Result<bool> {
        ensure!(
            serde_json::to_vec(&action)?.len() <= 128 * 1024,
            "Oversized action"
        );
        let mut events = self.app.bus.subscribe();
        let id = uid();
        let expires = now() + 300_000;
        self.change(|db, t, turn| {
            if t.status != Status::Running {
                return Err(stale());
            }
            let a = Approval {
                thread_id: t.thread_id.clone(),
                turn_id: t.turn_id.clone(),
                approval_id: id.clone(),
                agent: t.agent.clone(),
                cwd: self.folder.display().to_string(),
                action,
                scope: "once".into(),
                choices: vec!["allowOnce".into(), "deny".into()],
                expires_at: expires,
            };
            db.remember("approval", &t.turn_id, &a)?;
            set_status(db, t, turn, Status::Waiting)
        })
        .map_err(|_| Interrupted)?;
        let guard = Pending { sink: self, id };
        // The encrypted decision is scoped to this request only. A withdrawn
        // request, cancellation, timeout or process death cannot grant access.
        let poll = async {
            loop {
                let _ = events.recv().await;
                if now() >= expires {
                    return Ok(false);
                }
                let db = guard.sink.app.lock().map_err(|_| Interrupted)?;
                let (t, _) = guard.sink.current(&db).map_err(|_| Interrupted)?;
                if t.status == Status::Waiting {
                    continue;
                }
                if t.status != Status::Running {
                    return Err(Interrupted.into());
                }
                let value = db
                    .local::<(String, bool)>("decision", &t.turn_id)
                    .map_err(|_| Interrupted)?;
                let Some((id, allow)) = value else {
                    return Err(Interrupted.into());
                };
                if id != guard.id {
                    return Err(Interrupted.into());
                }
                db.conn.execute(
                    "DELETE FROM private WHERE kind='decision' AND id=?",
                    [&t.turn_id],
                )?;
                return Ok(allow && now() < expires);
            }
        };
        timeout(Duration::from_secs(300), poll)
            .await
            .unwrap_or(Ok(false))
    }
}
struct Pending {
    sink: Sink,
    id: String,
}
impl Drop for Pending {
    fn drop(&mut self) {
        let _ = self.sink.change(|db, t, turn| {
            if db
                .local::<(String, bool)>("decision", &t.turn_id)?
                .is_some_and(|(id, _)| id == self.id)
            {
                db.conn.execute(
                    "DELETE FROM private WHERE kind='decision' AND id=?",
                    [&t.turn_id],
                )?;
            }
            if t.status == Status::Waiting
                && db
                    .local::<Approval>("approval", &t.turn_id)?
                    .is_some_and(|a| a.approval_id == self.id)
            {
                db.conn.execute(
                    "DELETE FROM private WHERE kind='approval' AND id=?",
                    [&t.turn_id],
                )?;
                set_status(db, t, turn, Status::Running)?;
            }
            Ok(())
        });
    }
}

struct Transcript {
    sink: Sink,
    tail: Option<Item>,
    position: u64,
    bytes: usize,
}
impl Transcript {
    fn inbox(&self) -> queue::Inbox {
        queue::Inbox::new(&self.sink.app, &self.sink.thread)
    }

    fn steered(&mut self, delivery: &queue::Delivery, accepted: bool) -> anyhow::Result<()> {
        let position = self.position + 1;
        if accepted {
            self.bytes += delivery.prompt.len();
            ensure!(
                self.bytes <= 2 * 1024 * 1024 && position <= 4096,
                "Turn output limit"
            );
        }
        self.sink
            .change(|db, t, _| delivery.resolve(db, t, accepted, position))
            .map_err(|_| Interrupted)?;
        if accepted {
            self.position = position;
            self.tail = None;
        }
        Ok(())
    }

    fn emit(&mut self, event: Event) -> anyhow::Result<()> {
        let role = match event {
            Event::Session(id) => {
                return self
                    .sink
                    .change(|db, t, _| db.remember("session", &t.thread_id, &id))
                    .map_err(|_| Interrupted.into());
            }
            Event::Text(_) => "assistant",
            Event::Tool(_) => "tool",
        };
        let (Event::Tool(text) | Event::Text(text)) = event else {
            unreachable!()
        };
        self.bytes += text.len();
        ensure!(
            self.bytes <= 2 * 1024 * 1024 && self.position < 4096 && text.len() <= 256 * 1024,
            "Turn output limit"
        );
        let t = &self.sink.thread;
        if role == "tool"
            || self
                .tail
                .as_ref()
                .is_none_or(|item| item.role != role || item.text.len() + text.len() > 32768)
        {
            self.position += 1;
            self.tail = Some(Item {
                thread_id: t.thread_id.clone(),
                owner_id: t.owner_id.clone(),
                turn_id: t.turn_id.clone(),
                item_id: uid(),
                position: self.position,
                role: role.into(),
                text: String::new(),
                attachments: Vec::new(),
            });
        }
        let item = self.tail.as_mut().context("Missing item")?;
        item.text.push_str(&text);
        self.sink
            .change(|db, _, _| db.put("item", &item.item_id, item))
            .map_err(|_| Interrupted.into())
    }
}
impl App {
    pub fn launch(self: &Arc<Self>, job: Job) {
        let cancel = self.shutdown.child_token();
        let turn_id = job.thread.turn_id.clone();
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(turn_id.clone(), cancel.clone());
        let app = self.clone();
        tokio::spawn(async move {
            let sink = Sink {
                app: app.clone(),
                thread: job.thread.clone(),
                folder: job.folder.clone(),
            };
            let unavailable = Patch {
                thread_id: job.thread.thread_id.clone(),
                turn_id: turn_id.clone(),
                owner_id: job.thread.owner_id.clone(),
                files: vec![],
                preexisting: vec![],
                omitted: false,
                available: false,
            };
            let mut patch = unavailable.clone();
            let worker = sink.clone();
            let task = tokio::spawn(async move {
                let sink = worker;
                let prepared = prepare(&job, &sink, &cancel).await;
                let mut checkpoint = None;
                let (status, error) = match prepared {
                    Ok(Preparation::Interrupted) => (Status::Interrupted, None),
                    Ok(Preparation::Ready(before, snapshot)) => {
                        let key = job.credential.clone();
                        let future = run(job, sink.clone());
                        let result = tokio::select! {
                            biased;
                            _=cancel.cancelled()=>Ok(Err(anyhow::Error::from(Interrupted))),
                            result=timeout(Duration::from_secs(3600),future)=>result,
                        };
                        let folder = sink.folder.clone();
                        if let Some(before) = before
                            && let Ok(Some((changes, saved))) =
                                tokio::task::spawn_blocking(move || {
                                    let changes = git::changes(&folder, &before).ok()??;
                                    let saved = snapshot
                                        .and_then(|s| s.finish(&folder, &changes.files).ok());
                                    Some((changes, saved))
                                })
                                .await
                        {
                            checkpoint = saved;
                            patch.omitted = changes.omitted;
                            patch.files = changes.files;
                            patch.preexisting = changes.preexisting;
                            patch.available = true;
                            protect_patch(&mut patch, &key);
                        }
                        match result {
                            Ok(Ok(())) => (Status::Completed, None),
                            Ok(Err(e)) if e.is::<Interrupted>() => (Status::Interrupted, None),
                            Ok(Err(e)) => {
                                // Never serialize provider output or provider errors into status.
                                let code = match e.to_string().as_str() {
                                    "reauth_required" => "reauth_required",
                                    "resume_unavailable" => "resume_unavailable",
                                    "model_unavailable" => "model_unavailable",
                                    "sandbox_unavailable" => "sandbox_unavailable",
                                    _ => "worker_failed",
                                };
                                (Status::Failed, Some(code.into()))
                            }
                            Err(_) => (Status::Failed, Some("timeout".into())),
                        }
                    }
                    Err(_) if cancel.is_cancelled() => (Status::Interrupted, None),
                    Err(e) => (Status::Failed, Some(e.1.into())),
                };
                (status, error, patch, checkpoint)
            });
            let (status, error, patch, checkpoint) =
                task.await
                    .unwrap_or((Status::Interrupted, None, unavailable.clone(), None));
            let mut finished = false;
            for pause in [0, 50, 250, 1000] {
                if pause != 0 {
                    sleep(Duration::from_millis(pause)).await;
                }
                if sink
                    .complete(status, error.clone(), &patch, checkpoint.as_ref())
                    .is_ok()
                {
                    finished = true;
                    break;
                }
            }
            if !finished
                && sink
                    .complete(Status::Interrupted, None, &unavailable, None)
                    .is_err()
            {
                eprintln!(
                    "Could not persist final turn state. Restart to recover the interrupted turn."
                )
            }
            app.running
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&turn_id);
        });
    }
    pub fn stop(&self, id: &str) {
        if let Some(token) = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
        {
            token.cancel()
        }
    }
}
fn protect_patch(patch: &mut Patch, key: &str) {
    if !key.is_empty()
        && (patch
            .files
            .iter()
            .any(|file| file.path.contains(key) || file.patch.contains(key))
            || patch.preexisting.iter().any(|path| path.contains(key)))
    {
        patch.preexisting.clear();
        patch.files.clear();
        patch.available = false;
    }
}

enum Preparation {
    Interrupted,
    Ready(Option<git::Baseline>, Option<crate::restore::Snapshot>),
}

async fn prepare(job: &Job, sink: &Sink, cancel: &CancellationToken) -> Result<Preparation> {
    if cancel.is_cancelled() {
        return Ok(Preparation::Interrupted);
    }
    if job.native_login {
        if !matches!(job.thread.agent.as_str(), "codex" | "claude")
            || job.thread.access != Access::Read
            || !matches!(job.thread.location, Location::Local)
            || !job.credential.is_empty()
        {
            return Err(Error::invalid(
                "Native sign-in requires a read-only Local thread",
            ));
        }
        // No worktree creation, baseline capture or patch publication.
        return Ok(Preparation::Ready(None, None));
    }
    if job.setup
        && let Location::NewWorktree { base } = &job.thread.location
    {
        let (root, base, sink, cancel) =
            (job.root.clone(), base.clone(), sink.clone(), cancel.clone());
        // Finish recording a successful Git operation in the same blocking
        // task, even if shutdown drops the async waiter.
        tokio::task::spawn_blocking(move || {
            if cancel.is_cancelled() {
                return Ok(());
            }
            let sha = git::prepare(&root, &sink.folder, &base)?;
            sink.worktree_ready(sha)
        })
        .await
        .map_err(|_| Error::internal())??;
    }
    let folder = job.folder.clone();
    if cancel.is_cancelled() {
        return Ok(Preparation::Interrupted);
    }
    let edit = job.thread.access == Access::Edit;
    tokio::task::spawn_blocking(move || {
        let baseline = git::baseline(&folder)?;
        let checkpoint = if edit {
            crate::restore::Snapshot::capture(&folder).ok()
        } else {
            None
        };
        Ok(Preparation::Ready(Some(baseline), checkpoint))
    })
    .await
    .map_err(|_| Error::internal())?
}

async fn run(job: Job, sink: Sink) -> anyhow::Result<()> {
    let mut output = Transcript {
        sink,
        tail: None,
        position: 1,
        bytes: 0,
    };
    if job.thread.agent == "fake" {
        match job.prompt.as_str() {
            "wait" => {
                output.emit(Event::Text("waiting".into()))?;
                let delivery = output.inbox().next().await?;
                output.steered(&delivery, true)?;
                output.emit(Event::Text(delivery.prompt))?;
            }
            "question" => {
                let sink = &output.sink;
                let plan = |status| InteractionEvent::PlanUpdated {
                    explanation: None,
                    steps: vec![PlanStep {
                        step: "Prepare a summary".into(),
                        status,
                    }],
                };
                sink.activity(plan(PlanStatus::InProgress))?;
                let mut tools = crate::interaction::Tools::default();
                tools.start(sink, "demo", ToolKind::Read)?;
                tools.update(sink, "demo", ToolProgress::Working)?;
                let fields = vec![QuestionField {
                    field_id: "1".into(),
                    header: "Summary".into(),
                    question: "Which format should I use?".into(),
                    options: ["Brief", "Detailed"]
                        .into_iter()
                        .map(|label| QuestionOption {
                            label: label.into(),
                            description: format!("{label} summary"),
                        })
                        .collect(),
                    allow_text: false,
                }];
                let answer = sink.clone().ask(fields, None, Default::default()).await?;
                tools.end(sink, "demo", ToolOutcome::Completed)?;
                sink.activity(plan(PlanStatus::Completed))?;
                output.emit(Event::Tool("Read sample".into()))?;
                output.emit(Event::Text(answer.map_or_else(
                    || "No answer.".into(),
                    |a| format!("{} summary.", a[0].value),
                )))?;
            }
            "ask" => {
                let answer = output
                    .sink
                    .clone()
                    .approve(json!({"kind":"demo","description":"Record a simulated tool result"}))
                    .await?;
                output.emit(Event::Tool(
                    if answer { "approved" } else { "denied" }.into(),
                ))?;
                output.emit(Event::Text("Done.".into()))?;
            }
            "crash" => anyhow::bail!("simulated loss"),
            _ => {
                let mut chars = job.prompt.chars();
                let a = chars
                    .by_ref()
                    .take(job.prompt.chars().count().div_ceil(2))
                    .collect();
                output.emit(Event::Text(a))?;
                let mut inbox = output.inbox();
                tokio::select! {
                    delivery=inbox.next()=>{
                        let delivery=delivery?;
                        output.steered(&delivery,true)?;
                        output.emit(Event::Text(delivery.prompt))?;
                    }
                    _=sleep(Duration::from_millis(65))=>output.emit(Event::Text(chars.collect()))?,
                }
            }
        }
        return Ok(());
    }
    provider(job, output).await
}

/// Provider text can contain a key split across events. Only keep the lengths
/// of unresolved key prefixes, with the originating event for every byte.
/// Assistant text can stream immediately. A tool result is one item and waits
/// when its last bytes could still turn out to be part of a credential.
#[derive(Default)]
struct Filter {
    pending: Vec<Fragment>,
}

struct Fragment {
    tool: bool,
    bytes: usize,
    clean: String,
}

impl Fragment {
    fn take(&mut self) -> Event {
        let text = std::mem::take(&mut self.clean);
        if self.tool {
            Event::Tool(text)
        } else {
            Event::Text(text)
        }
    }
}

impl Filter {
    fn feed(&mut self, key: &str, tool: bool, chunk: &str) -> Vec<Event> {
        debug_assert!(key.is_ascii() && !key.is_empty());
        if chunk.is_empty() {
            return Vec::new();
        }
        let prefix = self.pending.iter().map(|part| part.bytes).sum::<usize>();
        let mut raw = Zeroizing::new(String::from(&key[..prefix]));
        raw.push_str(chunk);
        self.pending.push(Fragment {
            tool,
            bytes: chunk.len(),
            clean: String::new(),
        });

        let matches = raw.match_indices(key);
        let offset = matches.clone().last().map_or(0, |(i, _)| i + key.len());
        let held = (1..=(raw.len() - offset).min(key.len() - 1))
            .rev()
            .find(|&n| raw.ends_with(&key[..n]))
            .unwrap_or(0);
        let safe = raw.len() - held;
        let mut matches = matches.peekable();
        let mut out = Vec::new();
        let (mut cursor, mut end) = (0, 0);
        self.pending.retain_mut(|part| {
            end += part.bytes;
            let limit = end.min(safe);
            // Put each replacement in the event where the match began.
            // The cursor can pass this event's end when a match spans events.
            while let Some((at, _)) = matches.next_if(|&(at, _)| at < limit) {
                part.clean.push_str(&raw[cursor..at]);
                part.clean.push_str("[redacted]");
                cursor = at + key.len();
            }
            if cursor < limit {
                part.clean.push_str(&raw[cursor..limit]);
                cursor = limit;
            }
            part.bytes = part.bytes.min(end - limit);
            if (!part.tool || part.bytes == 0) && !part.clean.is_empty() {
                out.push(part.take());
            }
            part.bytes > 0
        });
        out
    }

    fn finish(self, key: &str) -> impl Iterator<Item = Event> {
        let mut start = 0;
        self.pending.into_iter().map(move |mut part| {
            part.clean.push_str(&key[start..start + part.bytes]);
            start += part.bytes;
            part.take()
        })
    }
}
fn contains_key(value: &Value, key: &str) -> bool {
    match value {
        Value::String(s) => s.contains(key),
        Value::Array(values) => values.iter().any(|v| contains_key(v, key)),
        Value::Object(entries) => entries
            .iter()
            .any(|(k, v)| k.contains(key) || contains_key(v, key)),
        _ => false,
    }
}
// A client may concatenate visible fields in a plan, or interleave those
// fields with transcript fragments. Track both orders without retaining key
// bytes. Reject a whole question rather than silently altering its options.
#[derive(Default)]
struct MetadataGuard {
    fields: usize,
    mixed: usize,
    from_field: bool,
}
impl MetadataGuard {
    fn prefix(key: &str, text: &str) -> usize {
        (1..=text.len().min(key.len().saturating_sub(1)))
            .rev()
            .find(|&n| text.ends_with(&key[..n]))
            .unwrap_or(0)
    }
    fn allows(&mut self, key: &str, values: impl IntoIterator<Item = impl AsRef<str>>) -> bool {
        let mut fields = Zeroizing::new(String::from(&key[..self.fields]));
        for value in values {
            fields.push_str(value.as_ref());
        }
        let mut mixed = Zeroizing::new(String::from(&key[..self.mixed]));
        mixed.push_str(&fields[self.fields..]);
        if fields.contains(key) || mixed.contains(key) {
            return false;
        }
        self.fields = Self::prefix(key, &fields);
        self.mixed = Self::prefix(key, &mixed);
        self.from_field = self.mixed > 0;
        true
    }
    fn output(&mut self, key: &str, text: &mut String) {
        // Filter handles text-to-text and tool-to-text boundaries. Intercept
        // only a match that began in a preceding plan or question.
        let mut mixed = Zeroizing::new(String::from(&key[..self.mixed]));
        mixed.push_str(text);
        if self.from_field
            && let Some(at) = mixed.find(key)
            && at < self.mixed
        {
            text.replace_range(..at + key.len() - self.mixed, "[redacted]");
            self.mixed = Self::prefix(key, text);
            self.from_field = false;
        } else {
            self.mixed = Self::prefix(key, &mixed);
            self.from_field &= self.mixed > text.len();
        }
    }
}

struct Peer {
    native_login: bool,
    filter: Filter,
    metadata: MetadataGuard,
    input: ChildStdin,
    reader: BufReader<ChildStdout>,
    buffer: Vec<u8>,
    output: Transcript,
    key: Zeroizing<String>,
}
impl Peer {
    fn plan(&mut self, explanation: Option<String>, steps: Vec<PlanStep>) -> anyhow::Result<()> {
        let fields = explanation.iter().chain(steps.iter().map(|s| &s.step));
        if !self.metadata.allows(&self.key, fields) {
            return Ok(());
        }
        self.output
            .sink
            .activity(InteractionEvent::PlanUpdated { explanation, steps })
    }

    async fn send(&mut self, value: Value) -> anyhow::Result<()> {
        let mut line = Zeroizing::new(serde_json::to_vec(&value)?);
        line.push(b'\n');
        self.input.write_all(&line).await?;
        Ok(())
    }
    // read_until is cancellation safe. Keep partial bytes across select! polls.
    async fn recv(&mut self) -> anyhow::Result<Value> {
        const LIMIT: usize = 2 * 1024 * 1024;
        let n = (&mut self.reader)
            .take((LIMIT - self.buffer.len()) as u64)
            .read_until(b'\n', &mut self.buffer)
            .await?;
        ensure!(
            n != 0 && self.buffer.last() == Some(&b'\n'),
            "Incomplete or oversized provider response"
        );
        let value = serde_json::from_slice(&self.buffer)?;
        self.buffer.clear();
        Ok(value)
    }
    async fn event(&mut self, event: Event) -> anyhow::Result<()> {
        if self.native_login {
            ensure!(!matches!(event, Event::Tool(_)), "sandbox_unavailable");
            return self.output.emit(event);
        }
        let tool = matches!(event, Event::Tool(_));
        let (Event::Text(mut text) | Event::Tool(mut text)) = event else {
            return self.output.emit(event);
        };
        self.metadata.output(&self.key, &mut text);
        for value in self.filter.feed(&self.key, tool, &text) {
            self.emit_filtered(value)?;
        }
        Ok(())
    }
    fn emit_filtered(&mut self, event: Event) -> anyhow::Result<()> {
        let event = match event {
            Event::Tool(body) => Event::Tool(format!("Tool\n{body}")),
            other => other,
        };
        self.output.emit(event)
    }
    fn approve(
        &self,
        action: Value,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send + 'static {
        let sink = self.output.sink.clone();
        let reject = self.native_login || contains_key(&action, &self.key);
        async move {
            if reject {
                return Ok(false);
            }
            sink.approve(action).await
        }
    }
}
// Bubblewrap has --die-with-parent on Linux. macOS lacks that primitive.
// A separate process in the worker's new group owns a read-only lease.
// Only the server holds the writer. Even SIGKILL closes the pipe, so the
// guardian can clean up an unresponsive provider without consulting a PID
// file after restart. Its own membership keeps the PGID from being reused.
#[cfg(target_os = "macos")]
pub(crate) struct Group {
    pid: i32,
    watcher: Option<tokio::process::Child>,
}
#[cfg(target_os = "macos")]
impl Group {
    pub(crate) fn watch(id: u32) -> anyhow::Result<Self> {
        let pid = i32::try_from(id)?;
        ensure!(pid > 1, "Invalid provider process group");
        let mut guard = Self { pid, watcher: None };
        // Fixed shell program. The only parameter is the freshly spawned
        // process group number, not a project path or provider argument.
        let watcher = tokio::process::Command::new("/bin/sh")
            .args([
                "-c",
                r#"IFS= read -r stop || kill -KILL -- "-$1""#,
                "lil-code-lease",
            ])
            .arg(id.to_string())
            .env_clear()
            .current_dir("/")
            .process_group(pid)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        guard.watcher = Some(watcher);
        Ok(guard)
    }
}
#[cfg(target_os = "macos")]
impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: positive child PID is the group we created, never our own group.
        unsafe {
            libc::kill(-self.pid, libc::SIGKILL);
        }
    }
}

async fn provider(job: Job, output: Transcript) -> anyhow::Result<()> {
    let app = &output.sink.app;
    let profile = app.lock().map_err(|_| Interrupted)?.profile.clone();
    let (home, cwd) = if job.native_login {
        ensure!(
            uuid::Uuid::parse_str(&job.thread.thread_id)?.to_string() == job.thread.thread_id,
            "Invalid thread ID"
        );
        let root = profile.join("native-workers");
        let private = root.join(&job.thread.thread_id);
        let home = private.join("home");
        let empty = private.join("empty");
        for dir in [&root, &private, &home, &empty] {
            native_codex::directory(dir).context("sandbox_unavailable")?;
        }
        (home, empty)
    } else {
        let home = profile.join("workers").join(&job.thread.thread_id);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&home)?;
        (home, job.folder)
    };
    let task = Task {
        prompt: job.prompt,
        cwd,
        image_urls: job.image_urls,
        native_login: job.native_login,
        edit: job.thread.access == Access::Edit,
        session: job.session,
        model: job.thread.model,
        effort: job.thread.effort,
        credential: job.credential,
    };
    if job.thread.agent == "claude" {
        return claude::run(task, output, &home).await;
    }
    let codex = job.thread.agent == "codex";
    let (path, args): (&Path, &[&str]) = if codex {
        (
            app.providers.codex.as_deref().context("No Codex")?,
            &[
                "app-server",
                "-c",
                "cli_auth_credentials_store=\"ephemeral\"",
            ],
        )
    } else {
        (
            app.providers.opencode.as_deref().context("No OpenCode")?,
            &["acp"],
        )
    };
    let (path, cwd, edit, network) = (
        path.to_owned(),
        task.cwd.clone(),
        task.edit,
        app.providers.network,
    );
    let (mut cmd, _login) = tokio::task::spawn_blocking(move || {
        if task.native_login {
            let guard = native_codex::LoginView::for_home(&home);
            native_codex::command(&path, &home, &cwd, network).map(|cmd| (cmd, Some(guard)))
        } else {
            sandbox::command(&path, args, &cwd, &home, edit, network).map(|cmd| (cmd, None))
        }
    })
    .await?
    .map_err(|e| {
        if e.to_string() == "reauth_required" {
            e
        } else {
            e.context("sandbox_unavailable")
        }
    })?;
    if !codex {
        opencode::configure(&mut cmd, &task);
    }
    #[cfg(target_os = "macos")]
    cmd.process_group(0);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("sandbox_unavailable")?;
    #[cfg(target_os = "macos")]
    let _group = Group::watch(child.id().context("Missing worker process")?)
        .context("sandbox_unavailable")?;
    let mut io = Peer {
        native_login: task.native_login,
        filter: Filter::default(),
        metadata: MetadataGuard::default(),
        input: child.stdin.take().context("Missing worker stdin")?,
        reader: BufReader::new(child.stdout.take().context("Missing worker stdout")?),
        buffer: vec![],
        output,
        key: task.credential.clone(),
    };
    if codex {
        codex::run(&mut io, &task).await?
    } else {
        opencode::run(&mut io, &task).await?
    }
    for end in std::mem::take(&mut io.filter).finish(&task.credential) {
        io.emit_filtered(end)?
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn offline(root: &Path) -> (axum::Router, Arc<App>, crate::Control) {
        let (router, _, control) = crate::open(
            &root.join("profile"),
            "isolated preparation test",
            Providers::default(),
            Some(([127, 0, 0, 1], 8765).into()),
            true,
        )
        .await
        .unwrap();
        (router, control.0.upgrade().unwrap(), control)
    }

    fn register(app: &Arc<App>, root: &Path) -> Value {
        let path = root.join("project");
        std::fs::create_dir(&path).unwrap();
        app.execute(
            app.owner,
            "project.register",
            json!({"requestId":"project","path":path,"trusted":true}),
        )
        .unwrap()["projectId"]
            .clone()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn shutdown_before_preparation_interrupts_and_preserves_the_queue() {
        let temp = tempfile::tempdir().unwrap();
        let (router, app, control) = offline(temp.path()).await;
        let project = register(&app, temp.path());
        let call = |name, params| app.execute(app.owner, name, params).unwrap();
        // No await until shutdown. The worker cannot have polled prepare yet.
        let first = call(
            "thread.start",
            json!({
                "requestId":"start","agent":"fake","projectId":project,"prompt":"ask"
            }),
        );
        let id = &first["threadId"];
        let queued = call(
            "queue.add",
            json!({
                "requestId":"next","threadId":id,"turnId":first["turnId"],"prompt":"later"
            }),
        );
        control.shutdown().await;
        drop((router, app));

        let (_router, app, _control) = offline(temp.path()).await;
        let read = |name| {
            app.execute(app.owner, name, json!({"threadId":id}))
                .unwrap()
        };
        let snapshot = read("thread.read");
        assert_eq!(snapshot["turns"][0]["status"], "interrupted");
        assert!(snapshot["turns"][0]["error"].is_null());
        assert_eq!(snapshot["items"].as_array().unwrap().len(), 1);
        let queue = read("queue.list");
        assert_eq!(queue["pausedReason"], "interrupted");
        assert_eq!(queue["items"][0]["queueId"], queued["queueId"]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cancellation_during_setup_keeps_the_completed_worktree_identity() {
        let temp = tempfile::tempdir().unwrap();
        let (router, app, control) = offline(temp.path()).await;
        let project = register(&app, temp.path());
        let call = |name, params| app.execute(app.owner, name, params).unwrap();
        let start = call(
            "thread.start",
            json!({
                "requestId":"start","agent":"fake","projectId":project,"prompt":"ask",
                "location":{"kind":"newWorktree","base":"HEAD"}
            }),
        );
        let id = start["threadId"].as_str().unwrap();
        let sink = {
            let db = app.lock().unwrap();
            Sink {
                app: app.clone(),
                thread: db.get("thread", id).unwrap(),
                folder: db.profile.join("worktrees").join(id),
            }
        };
        // Model a successful blocking worktree creation returning just after
        // cancellation. No Git process or provider is needed for this race.
        std::fs::create_dir_all(&sink.folder).unwrap();
        call(
            "turn.cancel",
            json!({
                "requestId":"stop","threadId":id,"turnId":start["turnId"]
            }),
        );
        let sha = "a".repeat(40);
        let mut stale = sink.clone();
        stale.thread.turn_id = uid();
        assert!(stale.worktree_ready("b".repeat(40)).is_err());
        drop(stale);
        sink.worktree_ready(sha.clone()).unwrap();
        assert!(sink.worktree_ready("b".repeat(40)).is_err());
        assert!(sink.change(|_, _, _| Ok(())).is_err());
        assert_eq!(
            call("thread.read", json!({"threadId":id}))["thread"]["status"],
            "stopping"
        );
        control.shutdown().await;
        assert!(sink.worktree_ready("b".repeat(40)).is_err());
        let folder = sink.folder.clone();
        drop((sink, router, app));

        let (_router, app, _control) = offline(temp.path()).await;
        let list = app
            .execute(app.owner, "worktree.list", json!({"projectId":project}))
            .unwrap();
        assert_eq!(list["worktrees"][0]["threadId"], id);
        assert_eq!(list["worktrees"][0]["baseCommit"], sha);
        // The synthetic folder has no Git metadata. Listing it must not
        // authorize removal without the independent cleanup checks.
        assert!(list["worktrees"][0]["expectedState"].is_null());
        let db = app.lock().unwrap();
        let thread: Thread = db.get("thread", id).unwrap();
        assert!(thread.status == Status::Cancelled);
        assert_eq!(thread.base_commit.as_ref(), Some(&sha));
        let (root, _) = crate::checkout::root(&db, &thread.project_id).unwrap();
        assert_eq!(
            crate::checkout::current(&db, &thread, &root).unwrap(),
            folder
        );
    }

    #[test]
    fn metadata_and_text_cannot_complete_each_others_key_fragments() {
        let key = "sample-only-key";
        for first in 1..key.len() {
            let (prefix, suffix) = key.split_at(first);
            let mut guard = MetadataGuard::default();
            assert!(!guard.allows(key, [prefix, suffix]));
            assert!(guard.allows(key, [prefix]));
            assert!(!guard.allows(key, [suffix]));
            for next in 0..suffix.len() {
                let mut guard = MetadataGuard::default();
                assert!(guard.allows(key, [prefix]));
                let (mut a, mut b) = (suffix[..next].to_owned(), suffix[next..].to_owned());
                guard.output(key, &mut a);
                guard.output(key, &mut b);
                assert_eq!(b, "[redacted]");
            }
            let mut guard = MetadataGuard::default();
            guard.output(key, &mut prefix.to_owned());
            assert!(!guard.allows(key, [suffix]));
        }
    }

    #[test]
    fn redact_before_storage_across_every_chunk_boundary() {
        let key = r#"fixture-"key\part"#;
        let message = format!("🖥 {key} {key} tail fixt");
        for split in 0..=message.len() {
            if !message.is_char_boundary(split) {
                continue;
            }
            let mut f = Filter::default();
            let mut events = f.feed(key, false, &message[..split]);
            events.extend(f.feed(key, true, &message[split..]));
            events.extend(f.finish(key));
            let filtered: String = events
                .into_iter()
                .map(|event| match event {
                    Event::Text(s) | Event::Tool(s) => s,
                    _ => unreachable!(),
                })
                .collect();
            assert_eq!(filtered, "🖥 [redacted] [redacted] tail fixt");
        }
        assert!(contains_key(&json!({"contents":[{"value":key}]}), key));
        assert!(!contains_key(&json!({"safe":true}), key));
    }
    #[test]
    fn preserve_tool_boundaries_while_redacting_across_roles() {
        let key = "local-key";
        type Parts<'a> = &'a [(bool, &'a str)];
        let cases: &[(Parts<'_>, Parts<'_>)] = &[
            (
                &[(true, "tool"), (false, "answer")],
                &[(true, "tool"), (false, "answer")],
            ),
            (
                &[(true, "tool"), (true, "other tool")],
                &[(true, "tool"), (true, "other tool")],
            ),
            (
                &[
                    (true, "tool"),
                    (true, "oc"),
                    (false, "al-"),
                    (true, "key done"),
                ],
                &[(true, "too[redacted]"), (true, " done")],
            ),
            (
                &[(false, "l"), (true, "oc"), (false, "al")],
                &[(false, "l"), (true, "oc"), (false, "al")],
            ),
        ];
        for (input, expected) in cases {
            let mut filter = Filter::default();
            let mut events = Vec::new();
            for &(tool, text) in *input {
                events.extend(filter.feed(key, tool, text));
            }
            events.extend(filter.finish(key));
            let actual: Vec<_> = events
                .iter()
                .map(|v| match v {
                    Event::Tool(s) => (true, s.as_str()),
                    Event::Text(s) => (false, s.as_str()),
                    Event::Session(_) => unreachable!(),
                })
                .collect();
            assert_eq!(&actual, expected);
        }
    }

    #[test]
    fn repeated_key_prefixes_match_whole_string_redaction() {
        for (key, text) in [
            ("aaab", "aaaaabaaabaaabaaaabaaa"),
            ("aba", "abababa [aba]aba ab"),
            ("x", "xxzzxx"),
        ] {
            for first in 0..=text.len() {
                for second in first..=text.len() {
                    let mut f = Filter::default();
                    let mut events = f.feed(key, true, &text[..first]);
                    events.extend(f.feed(key, false, &text[first..second]));
                    events.extend(f.feed(key, true, &text[second..]));
                    events.extend(f.finish(key));
                    let output: String = events
                        .into_iter()
                        .map(|e| match e {
                            Event::Text(text) | Event::Tool(text) => text,
                            Event::Session(_) => unreachable!(),
                        })
                        .collect();
                    assert_eq!(output, text.replace(key, "[redacted]"), "{first} {second}");
                }
            }
        }
    }

    #[test]
    fn saved_review_with_credential_in_path_or_text_is_unavailable() {
        let marker = "local-test-marker";
        for (path, body) in [(marker, "text"), ("file", marker)] {
            let mut patch = Patch {
                thread_id: uid(),
                turn_id: uid(),
                owner_id: uid(),
                available: true,
                omitted: false,
                preexisting: vec![path.into()],
                files: vec![FileChange {
                    path: path.into(),
                    status: "modified".into(),
                    patch: body.into(),
                    truncated: false,
                }],
            };
            protect_patch(&mut patch, marker);
            assert!(!patch.available);
            assert!(!serde_json::to_string(&patch).unwrap().contains(marker));
        }
    }
}
