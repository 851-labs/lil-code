//! All starts, follow-ups, retries, delegates and queued turns converge on
//! begin. Validation and history writes happen in the caller's transaction.

use super::{
    Scope, busy, check_prompt,
    location::{Start, Target},
    require_owner, set_status,
};
use crate::{
    App, Providers, accounts,
    db::Db,
    error::{Error, Result},
    now,
    terminal::Registry,
    uid,
    worker::Job,
};
use lil_code_protocol::{
    Grant, Item, ListSubagents, Project, Receipt, StartThread, StartTurn, Status, Thread, Turn,
};

/// Turn admission needs provider availability and local writer checks.
/// A prepared turn cannot publish events or start its own worker.
pub(crate) struct Turns<'a> {
    pub(super) scope: Scope<'a>,
    pub(super) providers: &'a Providers,
    terminals: &'a Registry,
}

#[must_use = "a prepared turn needs a worker after commit"]
pub(crate) struct PreparedTurn {
    pub(crate) receipt: Receipt,
    pub(crate) job: Box<Job>,
}

impl App {
    pub(crate) fn turns<'a>(&'a self, db: &'a Db, grant: &'a Grant) -> Turns<'a> {
        Turns {
            scope: Scope { db, grant },
            providers: &self.providers,
            terminals: &self.terminals,
        }
    }
}

impl Turns<'_> {
    pub(crate) fn start_thread(&self, input: StartThread) -> Result<PreparedTurn> {
        self.start_scoped(input, None)
    }

    pub(super) fn start_scoped(
        &self,
        input: StartThread,
        parent: Option<&Thread>,
    ) -> Result<PreparedTurn> {
        check_prompt(&input.prompt)?;
        if !self.scope.grant.permits(&input.project_id) {
            return Err(Error::forbidden());
        }
        self.scope.db.get::<Project>("project", &input.project_id)?;
        self.check_subscription(&input)?;
        // An explicit agent must not inherit another agent's account or model.
        let defaults = accounts::read_preferences(self.scope.db)?;
        let (agent, account_id, model) = match input.agent {
            Some(agent) => (agent, input.account_id, input.model),
            None => (
                defaults.default_agent.unwrap_or_else(|| "fake".into()),
                input.account_id.or(defaults.default_account_id),
                input.model.or(defaults.default_model),
            ),
        };
        let thread = Thread {
            thread_id: uid(),
            project_id: input.project_id,
            owner_id: self.scope.db.id(),
            title: input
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
            effort: input.effort,
            location: input.location,
            base_commit: parent.and_then(|thread| thread.base_commit.clone()),
            access: input.access,
            turn_id: uid(),
            status: Status::Running,
            updated_at: now(),
            pinned: false,
            archived: false,
            origin: None,
            parent: parent.map(|parent| ListSubagents {
                parent_thread_id: parent.thread_id.clone(),
                parent_turn_id: parent.turn_id.clone(),
            }),
            imported: None,
            path: None,
        };
        if let Some(parent) = parent {
            super::delegation::attach(self.scope.db, parent, &thread)?;
        }
        // Billing intent belongs to the owner. Peers only replicate the
        // immutable access level and route follow-ups to this same host.
        if let Some(mode) = input.subscription_mode {
            self.scope
                .db
                .remember("subscriptionMode", &thread.thread_id, &mode)?;
        }
        self.begin(thread, input.prompt, input.attachment_ids, 1)
    }

    pub(crate) fn start_turn(&self, input: StartTurn) -> Result<PreparedTurn> {
        check_prompt(&input.prompt)?;
        let thread = self.scope.thread(&input.thread_id)?;
        if thread.imported.is_some() {
            return Err(Error::conflict(
                "history_only",
                "Imported sessions are read-only",
            ));
        }
        require_owner(self.scope.db, &thread)?;
        if thread.status.active() {
            return Err(busy());
        }
        super::queue::ensure_empty(self.scope.db, &input.thread_id)?;
        self.follow_up(thread, input.prompt, input.attachment_ids, uid())
    }

    pub(super) fn follow_up(
        &self,
        mut thread: Thread,
        prompt: String,
        attachment_ids: Vec<String>,
        turn_id: String,
    ) -> Result<PreparedTurn> {
        let last: Turn = self.scope.db.get("turn", &thread.turn_id)?;
        thread.turn_id = turn_id;
        self.begin(thread, prompt, attachment_ids, last.number + 1)
    }

    pub(super) fn begin(
        &self,
        mut thread: Thread,
        prompt: String,
        attachment_ids: Vec<String>,
        number: u64,
    ) -> Result<PreparedTurn> {
        let target = Target::resolve(self.scope.db, self.terminals, &thread, number)?;
        self.authorize_account(&thread)?;
        let inputs = self.scope.inputs(&thread, attachment_ids, prompt.clone())?;
        let provider = self.provider(&thread, &inputs.prompt, target.start)?;
        let session = match target.start {
            Start::New | Start::Branch | Start::Delegate => None,
            Start::Resume if thread.agent == "fake" => None,
            Start::Resume => self.scope.db.resume_session(&thread.thread_id, number)?,
        };

        let path = target
            .folder
            .to_str()
            .ok_or_else(crate::projects::checkout::absent)?;
        self.scope
            .db
            .remember("checkout", &thread.thread_id, &path)?;
        let mut turn = Turn {
            thread_id: thread.thread_id.clone(),
            owner_id: thread.owner_id.clone(),
            turn_id: thread.turn_id.clone(),
            number,
            status: Status::Running,
            error: None,
        };
        set_status(self.scope.db, &mut thread, &mut turn, Status::Running)?;
        let user = Item {
            thread_id: thread.thread_id.clone(),
            owner_id: thread.owner_id.clone(),
            turn_id: thread.turn_id.clone(),
            item_id: uid(),
            role: "user".into(),
            position: 1,
            text: prompt,
            attachments: inputs.refs,
        };
        self.scope.db.put("item", &user.item_id, &user)?;
        let receipt = Receipt {
            thread_id: thread.thread_id.clone(),
            turn_id: thread.turn_id.clone(),
        };
        let job = Box::new(Job {
            peer: self
                .scope
                .grant
                .client_id
                .strip_prefix("device:")
                .map(str::to_owned),
            thread,
            prompt: inputs.prompt,
            image_urls: inputs.image_urls,
            folder: target.folder,
            worktree: target.worktree,
            provider,
            session,
        });
        Ok(PreparedTurn { receipt, job })
    }
}
