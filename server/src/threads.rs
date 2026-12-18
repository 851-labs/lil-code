//! Thread ownership lives in the signed thread. Checkout paths, provider
//! session handles, live approvals and worker lifetimes belong to this host.
use crate::{
    App, Change, accounts,
    api::Call,
    db::Db,
    error::{Error, Result},
    uid,
    worker::Job,
};
use lil_code_protocol::*;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub fn busy() -> Error {
    Error::conflict("busy", "A turn or another writer is already active")
}
pub fn stale() -> Error {
    Error::conflict("stale_approval", "The decision is no longer pending")
}
fn absent() -> Error {
    Error::conflict(
        "checkout_unavailable",
        "Restore or bind the project directory first",
    )
}

pub fn recover(db: &Db) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;
    for mut thread in db.list::<Thread>("thread")? {
        if thread.owner_id != db.id() || !thread.status.active() {
            continue;
        }
        let mut turn: Turn = db.get("turn", &thread.turn_id)?;
        turn.error = Some("worker_lost".into());
        set_status(db, &mut thread, &mut turn, Status::Interrupted)?;
        crate::queue::settle(db, &thread)?;
    }
    db.conn.execute(
        "DELETE FROM private WHERE kind IN ('approval','decision','question','answer')",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn set_status(db: &Db, thread: &mut Thread, turn: &mut Turn, status: Status) -> Result<()> {
    if turn.turn_id != thread.turn_id
        || turn.owner_id != db.id()
        || turn.thread_id != thread.thread_id
    {
        return Err(Error::conflict("stale_turn", "Turn is no longer current"));
    }
    if !status.active() {
        crate::interaction::finish(db, turn)?;
    }
    turn.status = status;
    thread.status = status;
    thread.updated_at = now();
    db.put("turn", &turn.turn_id, turn)?;
    db.put("thread", &thread.thread_id, thread)?;
    Ok(())
}

pub(crate) fn require_owner(db: &Db, t: &Thread) -> Result<()> {
    if db.id() == t.owner_id {
        return Ok(());
    }
    Err(Error::conflict(
        "wrong_owner",
        "Send execution commands to the thread's owner device",
    ))
}

pub(crate) fn check_prompt(s: &str) -> Result<()> {
    if s.trim().is_empty() || s.len() > 128 * 1024 {
        return Err(Error::invalid("Prompt must contain 1 to 131072 bytes"));
    }
    Ok(())
}

// Path strings do not identify directories on case-insensitive volumes.
// Keep the actual directory identity device-local and recheck it before use.
pub(crate) fn identity(p: &Path) -> Result<(u64, u64)> {
    let meta = p.symlink_metadata().map_err(|_| absent())?;
    if !meta.is_dir() {
        return Err(absent());
    }
    Ok((meta.dev(), meta.ino()))
}
fn directory(raw: &str) -> Result<PathBuf> {
    let p = Path::new(raw);
    if !p.is_dir() || p.canonicalize().ok().as_deref() != Some(p) {
        return Err(absent());
    }
    Ok(p.to_path_buf())
}
pub fn ensure_idle(db: &Db, project: &str) -> Result<()> {
    if db
        .list::<Thread>("thread")?
        .iter()
        .any(|t| t.owner_id == db.id() && t.project_id == project && t.status.active())
    {
        return Err(busy());
    }
    Ok(())
}

fn view(db: &Db, mut t: Thread) -> Result<Thread> {
    if t.owner_id == db.id() {
        t.path = db.local::<String>("checkout", &t.thread_id)?;
    } else {
        t.path = None;
    }
    t.pinned = flag(db, "pin", &t.thread_id)?;
    t.archived = flag(db, "organization", &t.thread_id)?;
    Ok(t)
}
fn flag(db: &Db, kind: &str, id: &str) -> Result<bool> {
    match db.get(kind, id) {
        Ok(v) => Ok(v),
        Err(e) if e.1 == "not_found" => Ok(false),
        Err(e) => Err(e),
    }
}

pub enum Effect {
    Launch(Box<Job>),
    Cancel(Vec<String>),
}
impl Effect {
    pub fn run(self, app: &Arc<App>) {
        match self {
            Self::Launch(job) => app.launch(*job),
            Self::Cancel(ids) => {
                for id in ids {
                    app.stop(&id)
                }
            }
        }
    }
}

impl Call<'_> {
    pub(crate) fn agents(&self, _: Empty) -> Result<Agents> {
        Ok(Agents {
            agents: ["fake", "codex", "opencode", "claude"]
                .into_iter()
                .map(|agent| Agent {
                    agent: agent.into(),
                    available: self.app.providers.available(agent),
                    requires_account: agent != "fake",
                })
                .collect(),
        })
    }
    pub(crate) fn rename(&mut self, p: ProjectUpdate) -> Result<ProjectId> {
        self.db.get::<Project>("project", &p.project_id)?;
        if p.name.trim().is_empty() || p.name.len() > 200 {
            return Err(Error::invalid("Invalid project name"));
        }
        self.db.put(
            "project",
            &p.project_id,
            &Project {
                project_id: p.project_id.clone(),
                name: p.name,
            },
        )?;
        self.changed = Some(Change::Project(p.project_id.clone()));
        Ok(ProjectId {
            project_id: p.project_id,
        })
    }
    pub(crate) fn thread(&self, id: &str) -> Result<Thread> {
        let t: Thread = self.db.get("thread", id)?;
        if !self.grant.permits(&t.project_id) {
            return Err(Error::forbidden());
        }
        Ok(t)
    }
    pub(crate) fn start_thread(&mut self, p: StartThread) -> Result<Receipt> {
        self.start_scoped(p, None)
    }
    pub(crate) fn start_scoped(
        &mut self,
        p: StartThread,
        parent: Option<&Thread>,
    ) -> Result<Receipt> {
        check_prompt(&p.prompt)?;
        if !self.grant.permits(&p.project_id) {
            return Err(Error::forbidden());
        }
        self.db.get::<Project>("project", &p.project_id)?;
        let pref = accounts::read_preferences(self.db)?;
        let use_defaults = p.agent.is_none();
        let agent = p
            .agent
            .or(pref.default_agent)
            .unwrap_or_else(|| "fake".into());
        let account_id = p.account_id.or(if use_defaults {
            pref.default_account_id
        } else {
            None
        });
        let model = p.model.or(if use_defaults {
            pref.default_model
        } else {
            None
        });
        let thread = Thread {
            thread_id: uid(),
            project_id: p.project_id,
            owner_id: self.db.id(),
            title: p
                .prompt
                .trim()
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(90)
                .collect(),
            agent,
            account_id,
            model,
            effort: p.effort,
            location: p.location,
            base_commit: parent.and_then(|t| t.base_commit.clone()),
            access: p.access,
            turn_id: uid(),
            status: Status::Running,
            updated_at: now(),
            pinned: false,
            archived: false,
            origin: None,
            parent: parent.map(|t| ListSubagents {
                parent_thread_id: t.thread_id.clone(),
                parent_turn_id: t.turn_id.clone(),
            }),
            imported: None,
            path: None,
        };
        if let Some(parent) = parent {
            crate::delegation::attach(self.db, parent, &thread)?;
        }
        self.begin(thread, p.prompt, p.attachment_ids, 1)
    }

    pub(crate) fn start_turn(&mut self, p: StartTurn) -> Result<Receipt> {
        check_prompt(&p.prompt)?;
        let thread = self.thread(&p.thread_id)?;
        if thread.imported.is_some() {
            return Err(Error::conflict(
                "history_only",
                "Imported sessions are read-only",
            ));
        }
        require_owner(self.db, &thread)?;
        if thread.status.active() {
            return Err(busy());
        }
        crate::queue::ensure_empty(self.db, &p.thread_id)?;
        self.follow_up(thread, p.prompt, p.attachment_ids, uid())
    }
    pub(crate) fn follow_up(
        &mut self,
        mut thread: Thread,
        prompt: String,
        attachment_ids: Vec<String>,
        turn_id: String,
    ) -> Result<Receipt> {
        let last: Turn = self.db.get("turn", &thread.turn_id)?;
        thread.turn_id = turn_id;
        self.begin(thread, prompt, attachment_ids, last.number + 1)
    }
    pub(crate) fn begin(
        &mut self,
        mut t: Thread,
        prompt: String,
        attachment_ids: Vec<String>,
        number: u64,
    ) -> Result<Receipt> {
        let binding = self
            .db
            .local::<Binding>("binding", &t.project_id)?
            .ok_or_else(absent)?;
        if !binding.trusted {
            return Err(Error::conflict("untrusted", "Project requires local trust"));
        }
        let root = directory(&binding.path)?;
        let source = identity(&root)?;
        if self
            .db
            .local::<(u64, u64)>("bindingIdentity", &t.project_id)?
            != Some(source)
        {
            return Err(absent());
        }
        // The branch inherits only the original checkout authority. Its first
        // execution always starts a fresh native provider session, even for
        // retry of turn one. Later turns must resume that branch's own session.
        let delegated = crate::delegation::is_child(self.db, &t.thread_id)?;
        if delegated && number != 1 {
            return Err(crate::delegation::single_turn());
        }
        let creating = number == 1 && t.origin.is_none() && !delegated;
        let first_branch_run = t
            .origin
            .as_ref()
            .is_some_and(|o| o.inherited_turns == number - 1);
        if creating {
            self.db.remember("source", &t.thread_id, &source)?;
        } else if self.db.local::<(u64, u64)>("source", &t.thread_id)? != Some(source)
            || (!first_branch_run
                && matches!(t.location, Location::NewWorktree { .. })
                && t.base_commit.is_none())
        {
            return Err(absent());
        }
        let setup = matches!(t.location, Location::NewWorktree { .. }) && t.base_commit.is_none();
        let folder = if setup {
            self.db.profile.join("worktrees").join(&t.thread_id)
        } else if creating {
            root.clone()
        } else {
            let raw = self
                .db
                .local::<String>("checkout", &t.thread_id)?
                .ok_or_else(absent)?;
            let path = directory(&raw)?;
            if self
                .db
                .local::<(u64, u64)>("checkoutIdentity", &t.thread_id)?
                != Some(identity(&path)?)
                || (matches!(t.location, Location::Local) && path != root)
            {
                return Err(absent());
            }
            path
        };
        let path = folder.to_str().ok_or_else(absent)?.to_owned();
        if creating && !setup {
            self.db
                .remember("checkoutIdentity", &t.thread_id, &source)?;
        }
        // Unique worktree destinations live inside the disjoint profile. They
        // are reserved by thread ID even before Git creates the directory.
        let active = self
            .db
            .list::<Thread>("thread")?
            .into_iter()
            .filter(|o| o.owner_id == t.owner_id && o.status.active())
            .collect::<Vec<_>>();
        if active.len() >= 16 {
            return Err(busy());
        }
        for other in active {
            if other.access != Access::Edit || t.access != Access::Edit {
                continue;
            }
            let other_path = self
                .db
                .local::<String>("checkout", &other.thread_id)?
                .ok_or_else(busy)?;
            let other_dir = Path::new(&other_path);
            if path == other_path
                || (!setup
                    && (other_dir.exists()
                        || !matches!(other.location, Location::NewWorktree { .. }))
                    && crate::sandbox::overlaps(&folder, other_dir).unwrap_or(true))
            {
                return Err(busy());
            }
        }
        // A run grant alone must never spend an account's budget or expose
        // the selected provider key to tools on another client's behalf.
        // Only local owners and authenticated full members have pairedRun.
        // It is intentionally absent from the public client Scope enum.
        if t.agent != "fake"
            && !self.grant.allows("pairedRun")
            && (self.grant.account_id.is_none() || self.grant.account_id != t.account_id)
        {
            return Err(Error::forbidden());
        }
        let inputs = self.inputs(&t, attachment_ids, prompt.clone())?;
        if !self.app.providers.available(&t.agent) {
            return Err(Error::conflict(
                "agent_unavailable",
                "Agent is not configured on this device",
            ));
        }
        if let Some(effort) = t.effort {
            let supported = match t.agent.as_str() {
                "codex" => effort != ReasoningEffort::Max,
                "claude" => !matches!(effort, ReasoningEffort::None | ReasoningEffort::Minimal),
                _ => false,
            };
            if !supported {
                return Err(Error::invalid("Choose an effort supported by this agent"));
            }
        }
        if t.agent == "opencode"
            && !t
                .model
                .as_deref()
                .is_some_and(|m| m.starts_with("openai/") && m.len() > 7)
        {
            return Err(Error::invalid("Choose an openai/ model for OpenCode"));
        }
        let native_login = match t.account_id.as_deref() {
            Some(id) => accounts::native_bound(self.db, id, &t.agent)?,
            None => false,
        };
        if !creating
            && self
                .db
                .local::<bool>("nativeSession", &t.thread_id)?
                .unwrap_or(false)
                != native_login
        {
            return Err(Error::conflict(
                "reauth_required",
                "Reconnect the original sign-in method for this thread",
            ));
        }
        // An issued run grant or a remote device can use an explicitly
        // portable account, never this machine's own interactive login.
        let credential = if native_login {
            if self.grant.client_id != "owner" || !self.grant.allows("admin") {
                return Err(Error::forbidden());
            }
            if !self.app.providers.network {
                return Err(Error::conflict(
                    "network_disabled",
                    "The local provider needs network access",
                ));
            }
            if t.access != Access::Read || !matches!(t.location, Location::Local) {
                return Err(Error::invalid(
                    "A local login requires a read-only Local thread",
                ));
            }
            let id = t.account_id.as_deref().ok_or_else(Error::forbidden)?;
            accounts::validate_native(self.db, id, &t.agent)?;
            self.db.remember("nativeSession", &t.thread_id, &true)?;
            Default::default()
        } else if t.agent == "fake" {
            if let Some(id) = &t.account_id
                && accounts::agent(self.db, id)? != "fake"
            {
                return Err(Error::invalid("Account does not match agent"));
            }
            Default::default()
        } else {
            let id = t
                .account_id
                .as_deref()
                .ok_or_else(|| Error::invalid("Choose a named account"))?;
            let key = accounts::credential(self.db, id, &t.agent)?;
            // This prompt and model become durable shared records.
            if inputs.prompt.contains(key.as_str())
                || t.model
                    .as_ref()
                    .is_some_and(|value| value.contains(key.as_str()))
            {
                return Err(Error::invalid(
                    "Keep the account credential out of prompts and model IDs",
                ));
            }
            key
        };
        let fresh = creating || first_branch_run || delegated;
        let session = if fresh {
            None
        } else {
            self.db.local::<String>("session", &t.thread_id)?
        };
        if !fresh && t.agent != "fake" && session.is_none() {
            return Err(Error::conflict(
                "resume_unavailable",
                "Provider did not return a resumable session",
            ));
        }
        self.db.remember("checkout", &t.thread_id, &path)?;
        let mut turn = Turn {
            thread_id: t.thread_id.clone(),
            owner_id: t.owner_id.clone(),
            turn_id: t.turn_id.clone(),
            number,
            status: Status::Running,
            error: None,
        };
        set_status(self.db, &mut t, &mut turn, Status::Running)?;
        let user = Item {
            thread_id: t.thread_id.clone(),
            owner_id: t.owner_id.clone(),
            turn_id: t.turn_id.clone(),
            item_id: uid(),
            role: "user".into(),
            position: 1,
            text: prompt,
            attachments: inputs.refs,
        };
        self.db.put("item", &user.item_id, &user)?;
        let receipt = Receipt {
            thread_id: t.thread_id.clone(),
            turn_id: t.turn_id.clone(),
        };
        self.changed = Some(Change::Project(t.project_id.clone()));
        self.effect = Some(Effect::Launch(Box::new(Job {
            thread: t,
            prompt: inputs.prompt,
            image_urls: inputs.image_urls,
            folder,
            root,
            setup,
            credential,
            native_login,
            session,
        })));
        Ok(receipt)
    }

    pub(crate) fn cancel(&mut self, p: Cancel) -> Result<Ack> {
        let t = self.thread(&p.thread_id)?;
        require_owner(self.db, &t)?;
        if t.turn_id != p.turn_id || !t.status.active() {
            return Err(Error::conflict("stale_turn", "Turn has already ended"));
        }
        let mut targets = crate::delegation::active_children(self.db, &t)?;
        self.changed = Some(Change::Project(t.project_id.clone()));
        targets.push(t);
        let mut ids = Vec::with_capacity(targets.len());
        for mut target in targets {
            let mut turn = self.db.get::<Turn>("turn", &target.turn_id)?;
            set_status(self.db, &mut target, &mut turn, Status::Stopping)?;
            self.db.conn.execute(
                "DELETE FROM private WHERE kind IN ('approval','decision','question','answer') AND id=?",
                [&target.turn_id],
            )?;
            ids.push(target.turn_id);
        }
        self.effect = Some(Effect::Cancel(ids));
        Ok(Ack { ok: true })
    }
    pub(crate) fn answer(&mut self, p: Respond) -> Result<Ack> {
        let mut t = self.thread(&p.thread_id)?;
        require_owner(self.db, &t)?;
        if t.turn_id != p.turn_id || t.status != Status::Waiting {
            return Err(stale());
        }
        let approval = self
            .db
            .local::<Approval>("approval", &p.turn_id)?
            .ok_or_else(stale)?;
        if approval.approval_id != p.approval_id || approval.expires_at <= now() {
            return Err(stale());
        }
        let mut turn = self.db.get::<Turn>("turn", &p.turn_id)?;
        self.db.conn.execute(
            "DELETE FROM private WHERE kind='approval' AND id=?",
            [&p.turn_id],
        )?;
        self.db.remember(
            "decision",
            &p.turn_id,
            &(p.approval_id, matches!(p.decision, Decision::AllowOnce)),
        )?;
        set_status(self.db, &mut t, &mut turn, Status::Running)?;
        self.changed = Some(Change::Project(t.project_id));
        Ok(Ack { ok: true })
    }
    pub(crate) fn update_thread(&mut self, p: ThreadUpdate) -> Result<Ack> {
        let t = self.thread(&p.thread_id)?;
        if let Some(v) = p.pinned {
            self.db.put("pin", &p.thread_id, &v)?
        }
        if let Some(v) = p.archived {
            self.db.put("organization", &p.thread_id, &v)?
        }
        self.changed = Some(Change::Project(t.project_id));
        Ok(Ack { ok: true })
    }
    pub(crate) fn threads(&self, p: ThreadsQuery) -> Result<Threads> {
        let mut threads = vec![];
        for t in self.db.list::<Thread>("thread")? {
            if self.grant.permits(&t.project_id)
                && p.project_id.as_ref().is_none_or(|id| id == &t.project_id)
            {
                let t = view(self.db, t)?;
                if p.include_archived || !t.archived {
                    threads.push(t)
                }
            }
        }
        threads.sort_by_key(|t| std::cmp::Reverse((t.pinned, t.updated_at)));
        Ok(Threads { threads })
    }
    pub(crate) fn snapshot(&self, p: ThreadQuery) -> Result<Snapshot> {
        let t = view(self.db, self.thread(&p.thread_id)?)?;
        let limit = p.limit.unwrap_or(20);
        if !(1..=100).contains(&limit) {
            return Err(Error::invalid("Use a page size from 1 to 100 turns"));
        }
        let (turns, mut items, before) = self.db.page(&t, p.before, limit)?;
        crate::attachments::resolve_history(self.db, &t, &mut items)?;
        let pending = if t.owner_id == self.db.id() && t.status == Status::Waiting {
            self.db
                .local::<Approval>("approval", &t.turn_id)?
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };
        Ok(Snapshot {
            seq: self.db.revision()?,
            thread: t,
            turns,
            items,
            pending,
            before,
        })
    }
    pub(crate) fn review(&self, p: Review) -> Result<Patch> {
        let t = self.thread(&p.thread_id)?;
        let patch = self
            .db
            .get::<Patch>("patch", p.turn_id.as_ref().unwrap_or(&t.turn_id))?;
        if patch.thread_id != t.thread_id || patch.owner_id != t.owner_id {
            return Err(Error::missing());
        }
        Ok(patch)
    }
}
