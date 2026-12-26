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
use miso_protocol::{
    Access, AccountAuth, Grant, Item, ListSubagents, Receipt, StartThread, StartTurn, Status,
    Thread, Turn,
};
use miso_store::kinds;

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
        let db = self.scope.db;
        if !self
            .scope
            .grant
            .permits_thread(input.project_id.as_deref(), input.account_id.as_deref())
        {
            return Err(Error::forbidden());
        }
        if let Some(project) = &input.project_id {
            db.read(kinds::PROJECT, project)?;
        }
        // Resolve the caller's choice before consulting defaults. Choosing
        // one account must never pick a different agent or a saved model
        // for another account.
        let using_defaults = input.agent.is_none()
            && input.account_id.is_none()
            && self.scope.grant.allows("pairedRun");
        let (agent, account_id, model) = if using_defaults {
            let defaults = accounts::read_preferences(db)?;
            (
                defaults.default_agent,
                defaults.default_account_id,
                input.model.or(defaults.default_model),
            )
        } else {
            (input.agent, input.account_id, input.model)
        };
        let agent = match &account_id {
            Some(id) => {
                if !self.scope.grant.allows("pairedRun")
                    && self.scope.grant.account_id.as_ref() != Some(id)
                {
                    return Err(Error::forbidden());
                }
                let selected = accounts::agent(db, id)?;
                if agent.as_ref().is_some_and(|value| value != &selected) {
                    return Err(accounts::account_mismatch());
                }
                // A synced preference may have been set on a different device.
                // Starting separately billed work needs a deliberate selection.
                if using_defaults && accounts::auth(db, id)? == AccountAuth::ApiKey {
                    return Err(Error::invalid(
                        "Choose an explicit accountId for API key billing",
                    ));
                }
                selected
            }
            None => agent.unwrap_or_else(|| "fake".into()),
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
            base_commit: parent
                .filter(|_| input.access != Access::None)
                .and_then(|thread| thread.base_commit.clone()),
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
        self.begin(thread, input.prompt, input.attachment_ids, 1)
    }

    pub(crate) fn start_turn(&self, input: StartTurn) -> Result<PreparedTurn> {
        check_prompt(&input.prompt)?;
        let mut thread = self.scope.thread(&input.thread_id)?;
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
        if input
            .expected_head_turn_id
            .is_some_and(|head| head != thread.turn_id)
        {
            return Err(Error::conflict(
                "stale_turn",
                "Reload the conversation before sending",
            ));
        }
        if let Some(access) = input.access
            && access != thread.access
        {
            if !self.scope.grant.allows("pairedRun") {
                return Err(Error::forbidden());
            }
            thread.access = access;
        }
        self.follow_up(thread, input.prompt, input.attachment_ids, uid())
    }

    pub(super) fn follow_up(
        &self,
        mut thread: Thread,
        prompt: String,
        attachment_ids: Vec<String>,
        turn_id: String,
    ) -> Result<PreparedTurn> {
        let last: Turn = self.scope.db.read(kinds::TURN, &thread.turn_id)?;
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
        super::queue::authorize_run(self.scope.grant, &thread)?;
        self.check_target(&thread)?;
        let target = Target::resolve(self.scope.db, self.terminals, &thread, number)?;
        let inputs = self.scope.inputs(&thread, attachment_ids, prompt.clone())?;
        let provider = self.provider(&thread, &inputs.prompt)?;
        let session = match target.start {
            Start::New | Start::Branch | Start::Delegate => None,
            Start::Resume if thread.agent == "fake" => None,
            Start::Resume => {
                let db = self.scope.db;
                let previous = db.read(kinds::THREAD, &thread.thread_id)?;
                if previous.access == thread.access {
                    db.resume_session(&thread.thread_id, number)?
                } else {
                    // Never resume a provider process with its old tools.
                    // This and the new policy commit together or roll back.
                    db.reset_session(&thread.thread_id)?;
                    None
                }
            }
        };

        if thread.access != Access::None {
            target
                .folder
                .to_str()
                .ok_or_else(crate::projects::checkout::absent)?;
            self.scope
                .db
                .write_local(kinds::CHECKOUT, &thread.thread_id, &target.folder)?;
        }
        let mut turn = Turn {
            access: thread.access,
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
        self.scope.db.write(kinds::ITEM, &user.item_id, &user)?;
        let receipt = Receipt {
            thread_id: thread.thread_id.clone(),
            turn_id: thread.turn_id.clone(),
        };
        let job = Box::new(Job {
            client_id: self.scope.grant.client_id.clone(),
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
