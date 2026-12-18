//! Both events and timers revalidate the original checkout and portable
//! account before using the ordinary, project-scoped thread start path.
use super::{PreparedRun, StoredTask, scheduler};
use crate::{
    App, accounts,
    api::Call,
    db::Db,
    error::{Error, Result},
    threads, uid,
};
use lil_code_protocol::{
    Binding, CreateTask, Grant, Location, Project, StartThread, TaskInfo, TaskTrigger, TriggerTask,
};
use std::{path::Path, sync::Arc};

impl StoredTask {
    pub(super) fn new(db: &Db, input: CreateTask) -> Result<Self> {
        let info = TaskInfo {
            task_id: uid(),
            project_id: input.project_id,
            agent: input.agent,
            account_id: input.account_id,
            model: input.model,
            access: input.access,
            prompt: input.prompt,
            paused: input.paused,
            next_due_at: first_due(&input.trigger)?,
            trigger: input.trigger,
            run_count: 0,
        };
        let source = verify(db, &info)?;
        Ok(Self { info, source })
    }

    pub(super) fn check_event(&self, input: &TriggerTask) -> Result<()> {
        let trigger = &self.info.trigger;
        let matches_event =
            matches!(trigger, TaskTrigger::Event { event_type } if event_type == &input.event_type);
        if !matches_event {
            return Err(Error::invalid("The event type must match this task"));
        }
        let id = &input.event_id;
        if id.trim().is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return Err(Error::invalid("Supply a stable event ID of 1 to 128 bytes"));
        }
        Ok(())
    }

    pub(super) fn prepare(&self, app: &Arc<App>, db: &Db) -> Result<PreparedRun> {
        let task = &self.info;
        if task.paused {
            return Err(Error::conflict(
                "task_paused",
                "Resume this task before dispatch",
            ));
        }
        if verify(db, task)? != self.source {
            return Err(Error::conflict(
                "checkout_unavailable",
                "The task's checkout has changed",
            ));
        }
        threads::ensure_idle(db, &task.project_id)?;

        // No owner token, native session or permission to answer approvals.
        let grant = Grant {
            client_id: format!("task:{}", task.task_id),
            scopes: vec!["run".into()],
            project_id: Some(task.project_id.clone()),
            account_id: task.account_id.clone(),
        };
        let mut call = Call {
            app,
            db,
            grant: &grant,
            welcome: None,
            session: None,
            changed: None,
            effect: None,
        };
        let receipt = call.start_thread(thread_input(task))?;
        let effect = call.effect.ok_or_else(Error::internal)?;
        Ok(PreparedRun { receipt, effect })
    }
}

fn thread_input(task: &TaskInfo) -> StartThread {
    StartThread {
        request_id: format!("{}:{}", task.task_id, task.run_count + 1),
        project_id: task.project_id.clone(),
        agent: Some(task.agent.clone()),
        account_id: task.account_id.clone(),
        model: task.model.clone(),
        effort: None,
        attachment_ids: vec![],
        access: task.access,
        location: Location::Local,
        prompt: task.prompt.clone(),
    }
}

fn first_due(trigger: &TaskTrigger) -> Result<Option<u64>> {
    match trigger {
        TaskTrigger::Schedule { due_at, repeat } => {
            scheduler::check_schedule(*due_at, repeat.as_ref())?;
            Ok(Some(*due_at))
        }
        TaskTrigger::Event { event_type } => {
            if !(1..=96).contains(&event_type.len())
                || !event_type
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            {
                return Err(Error::invalid("Choose a simple event name up to 96 bytes"));
            }
            Ok(None)
        }
    }
}

fn verify(db: &Db, task: &TaskInfo) -> Result<(u64, u64)> {
    let source = trusted_checkout(db, &task.project_id)?;
    threads::check_prompt(&task.prompt)?;
    if !matches!(task.agent.as_str(), "fake" | "codex" | "opencode") {
        return Err(Error::invalid("Choose a supported agent"));
    }
    let model = task.model.as_deref();
    if model.is_some_and(|m| m.is_empty() || m.len() > 128 || m.contains(char::is_whitespace))
        || (task.agent == "opencode"
            && !model.is_some_and(|m| m.starts_with("openai/") && m.len() > 7))
    {
        return Err(Error::invalid("Select a valid model for this agent"));
    }
    check_account(db, task)?;
    Ok(source)
}

fn trusted_checkout(db: &Db, project: &str) -> Result<(u64, u64)> {
    db.get::<Project>("project", project)?;
    let missing = || {
        Error::conflict(
            "checkout_unavailable",
            "Restore the task's original checkout",
        )
    };
    let binding = db
        .local::<Binding>("binding", project)?
        .ok_or_else(missing)?;
    if !binding.trusted {
        return Err(Error::conflict("untrusted", "Project requires local trust"));
    }
    let source = threads::identity(Path::new(&binding.path))?;
    if db.local::<(u64, u64)>("bindingIdentity", project)? != Some(source) {
        return Err(missing());
    }
    Ok(source)
}

fn check_account(db: &Db, task: &TaskInfo) -> Result<()> {
    if task.agent == "fake" {
        if let Some(id) = &task.account_id
            && accounts::agent(db, id)? != task.agent
        {
            return Err(Error::invalid("Account does not match agent"));
        }
        return Ok(());
    }
    // A provider must have a portable key at creation and at dispatch.
    let id = task
        .account_id
        .as_deref()
        .ok_or(Error::invalid("Choose a portable API-key account"))?;
    let key = accounts::credential(db, id, &task.agent)?;
    if task.prompt.contains(key.as_str())
        || task
            .model
            .as_ref()
            .is_some_and(|m| m.contains(key.as_str()))
    {
        return Err(Error::invalid(
            "Keep the account credential out of task inputs",
        ));
    }
    Ok(())
}
