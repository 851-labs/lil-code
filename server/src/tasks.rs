//! Per-profile, owner-enabled timers and explicit named events. Only normal
//! thread records replicate. Task definitions, event IDs and receipts stay in
//! the local encrypted store. Each launch and its occurrence commit together.
use crate::{
    App, Change, accounts,
    api::Call,
    db::Db,
    error::{Error, Result},
    threads::{self, Effect, now},
    uid,
};
use lil_code_protocol::*;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Arc, time::Duration};

const MAX_TASKS: i64 = 64;
const MAX_TIME: u64 = (1 << 53) - 1;

#[derive(Serialize, Deserialize)]
struct Stored {
    info: TaskInfo,
    // Pin the trusted checkout. Rebinding a project must not redirect a job.
    source: (u64, u64),
}

// A fresh generation fences old timer loops after disable / re-enable.
pub(crate) fn enabled(db: &Db) -> Result<Option<String>> {
    db.local("taskConfig", "generation")
}

fn require_enabled(db: &Db) -> Result<()> {
    enabled(db)?.ok_or(Error::conflict(
        "tasks_disabled",
        "Enable tasks explicitly on this profile first",
    ))?;
    Ok(())
}

fn verify(db: &Db, task: &TaskInfo) -> Result<(u64, u64)> {
    db.get::<Project>("project", &task.project_id)?;
    let missing = || {
        Error::conflict(
            "checkout_unavailable",
            "Restore the task's original checkout",
        )
    };
    let binding = db
        .local::<Binding>("binding", &task.project_id)?
        .ok_or_else(missing)?;
    if !binding.trusted {
        return Err(Error::conflict("untrusted", "Project requires local trust"));
    }
    let source = threads::identity(Path::new(&binding.path))?;
    if db.local::<(u64, u64)>("bindingIdentity", &task.project_id)? != Some(source) {
        return Err(missing());
    }
    threads::check_prompt(&task.prompt)?;
    if !matches!(task.agent.as_str(), "fake" | "codex" | "opencode") {
        return Err(Error::invalid("Choose a supported agent"));
    }
    if task
        .model
        .as_ref()
        .is_some_and(|m| m.is_empty() || m.len() > 128 || m.contains(char::is_whitespace))
        || (task.agent == "opencode"
            && !task
                .model
                .as_ref()
                .is_some_and(|m| m.starts_with("openai/") && m.len() > 7))
    {
        return Err(Error::invalid("Select a valid model for this agent"));
    }
    if task.agent == "fake" {
        if let Some(id) = &task.account_id
            && accounts::agent(db, id)? != task.agent
        {
            return Err(Error::invalid("Account does not match agent"));
        }
    } else {
        // Positive portable-key check on both creation and dispatch. Never
        // inherit a default account or fall back to the user's native login.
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
    }
    Ok(source)
}

fn first_due(trigger: &TaskTrigger) -> Result<Option<u64>> {
    match trigger {
        TaskTrigger::Schedule { due_at, repeat } => {
            if !(1..=MAX_TIME).contains(due_at) {
                return Err(Error::invalid("Expected positive Unix milliseconds"));
            }
            if let Some(r) = repeat
                && (!(60..=31_536_000).contains(&r.interval_seconds)
                    || !(2..=1000).contains(&r.max_runs)
                    || due_at + r.interval_seconds * 1000 * (r.max_runs - 1) > MAX_TIME)
            {
                return Err(Error::invalid(
                    "Choose a 60 second to one year interval and 2 to 1000 total runs",
                ));
            }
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

// Coalesce missed intervals to the most recent elapsed slot. Move forward on
// the original cadence, even if this attempt is blocked or a process restarts.
fn slot(next: u64, at: u64, repeat: Option<&TaskRepeat>, runs: u64) -> (u64, Option<u64>) {
    let Some(repeat) = repeat else {
        return (next, None);
    };
    let interval = repeat.interval_seconds * 1000;
    let due = next + (at - next) / interval * interval;
    let following = (runs + 1 < repeat.max_runs).then_some(due + interval);
    (due, following)
}

fn run_key(task: &str) -> String {
    format!("taskRun:{task}")
}
fn load_run(db: &Db, task: &str, number: u64) -> Result<TaskRun> {
    db.local(&run_key(task), &format!("{number:020}"))?
        .ok_or_else(Error::missing)
}

// The private table has a unique (kind, id) key. Never replace an occurrence.
fn insert(db: &Db, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
    db.conn.execute(
        "INSERT INTO private VALUES(?,?,?)",
        params![kind, id, serde_json::to_string(value)?],
    )?;
    Ok(())
}

impl Stored {
    fn get(db: &Db, id: &str) -> Result<Self> {
        db.local("task", id)?.ok_or_else(Error::missing)
    }

    fn save(&self, db: &Db) -> Result<()> {
        let task = &self.info;
        db.remember("task", &task.task_id, self)?;
        // Keep a tiny due index so an idle tick never scans the prompt text.
        if let Some(due) = task.next_due_at
            && !task.paused
        {
            db.remember("taskDue", &task.task_id, &due)?;
        } else {
            db.conn.execute(
                "DELETE FROM private WHERE kind='taskDue' AND id=?",
                [&task.task_id],
            )?;
        }
        Ok(())
    }

    fn launch(&self, app: &Arc<App>, db: &Db) -> Result<(Receipt, Effect)> {
        let t = &self.info;
        if t.paused {
            return Err(Error::conflict(
                "task_paused",
                "Resume this task before dispatch",
            ));
        }
        if verify(db, t)? != self.source {
            return Err(Error::conflict(
                "checkout_unavailable",
                "The task's checkout has changed",
            ));
        }
        threads::ensure_idle(db, &t.project_id)?;
        // A task receives a project/account-bound run grant, never an owner
        // token or permission to answer approvals.
        let grant = Grant {
            client_id: format!("task:{}", t.task_id),
            scopes: vec!["run".into()],
            project_id: Some(t.project_id.clone()),
            account_id: t.account_id.clone(),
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
        let receipt = call.start_thread(StartThread {
            request_id: format!("{}:{}", t.task_id, t.run_count + 1),
            project_id: t.project_id.clone(),
            agent: Some(t.agent.clone()),
            account_id: t.account_id.clone(),
            model: t.model.clone(),
            effort: None,
            attachment_ids: vec![],
            access: t.access,
            location: Location::Local,
            prompt: t.prompt.clone(),
        })?;
        Ok((receipt, call.effect.ok_or_else(Error::internal)?))
    }

    fn record(
        &mut self,
        db: &Db,
        at: u64,
        due_at: Option<u64>,
        event_id: Option<String>,
        result: std::result::Result<&Receipt, &Error>,
    ) -> Result<()> {
        let t = &mut self.info;
        t.run_count += 1;
        let row = TaskRun {
            task_id: t.task_id.clone(),
            run_number: t.run_count,
            started_at: at,
            due_at,
            event_id,
            thread_id: result.ok().map(|r| r.thread_id.clone()),
            turn_id: result.ok().map(|r| r.turn_id.clone()),
            status: if result.is_ok() {
                Status::Running
            } else {
                Status::Failed
            },
            error: result.err().map(|err| err.1.into()),
        };
        insert(
            db,
            &run_key(&t.task_id),
            &format!("{:020}", t.run_count),
            &row,
        )?;
        self.save(db)
    }
}

impl Call<'_> {
    pub(crate) fn configure_tasks(&mut self, p: ConfigureTasks) -> Result<Ack> {
        if p.enabled {
            if enabled(self.db)?.is_none() {
                let generation = uid();
                self.db.remember("taskConfig", "generation", &generation)?;
                self.effect = Some(Effect::Scheduler(generation));
            }
        } else {
            self.db.conn.execute(
                "DELETE FROM private WHERE kind='taskConfig' AND id='generation'",
                [],
            )?;
        }
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }
    pub(crate) fn create_task(&mut self, p: CreateTask) -> Result<TaskId> {
        require_enabled(self.db)?;
        let count: i64 =
            self.db
                .conn
                .query_row("SELECT count(*) FROM private WHERE kind='task'", [], |r| {
                    r.get(0)
                })?;
        if count >= MAX_TASKS {
            return Err(Error::invalid("At most 64 tasks per profile"));
        }
        let task_id = uid();
        let info = TaskInfo {
            task_id: task_id.clone(),
            project_id: p.project_id,
            agent: p.agent,
            account_id: p.account_id,
            model: p.model,
            access: p.access,
            prompt: p.prompt,
            paused: p.paused,
            next_due_at: first_due(&p.trigger)?,
            trigger: p.trigger,
            run_count: 0,
        };
        let source = verify(self.db, &info)?;
        Stored { info, source }.save(self.db)?;
        self.changed = Some(Change::Refresh);
        Ok(TaskId { task_id })
    }
    pub(crate) fn list_tasks(&self, _: Empty) -> Result<Tasks> {
        let mut query = self
            .db
            .conn
            .prepare("SELECT body FROM private WHERE kind='task' ORDER BY id")?;
        let tasks = query
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|body| Ok(serde_json::from_str::<Stored>(&body?)?.info))
            .collect::<Result<Vec<_>>>()?;
        Ok(Tasks {
            enabled: enabled(self.db)?.is_some(),
            tasks,
        })
    }
    pub(crate) fn pause_task(&mut self, p: PauseTask) -> Result<Ack> {
        let mut task = Stored::get(self.db, &p.task_id)?;
        task.info.paused = p.paused;
        task.save(self.db)?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }
    pub(crate) fn delete_task(&mut self, p: DeleteTask) -> Result<Ack> {
        if self.db.conn.execute(
            "DELETE FROM private WHERE kind IN ('task','taskDue') AND id=?",
            [p.task_id],
        )? == 0
        {
            return Err(Error::missing());
        }
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }
    pub(crate) fn trigger_task(&mut self, p: TriggerTask) -> Result<TaskReceipt> {
        let mut task = Stored::get(self.db, &p.task_id)?;
        if !matches!(&task.info.trigger,TaskTrigger::Event{event_type} if *event_type==p.event_type)
        {
            return Err(Error::invalid("The event type must match this task"));
        }
        if p.event_id.trim().is_empty()
            || p.event_id.len() > 128
            || p.event_id.chars().any(char::is_control)
        {
            return Err(Error::invalid("Supply a stable event ID of 1 to 128 bytes"));
        }
        let key = format!("taskEvent:{}", p.task_id);
        if let Some(receipt) = self.db.local(&key, &p.event_id)? {
            return Ok(receipt);
        }
        // Disabling dispatch blocks new work, not acknowledgement of a committed run.
        require_enabled(self.db)?;
        let (receipt, effect) = task.launch(self.app, self.db)?;
        task.record(self.db, now(), None, Some(p.event_id.clone()), Ok(&receipt))?;
        let result = TaskReceipt {
            task_id: p.task_id,
            run_number: task.info.run_count,
            thread_id: receipt.thread_id,
            turn_id: receipt.turn_id,
        };
        insert(self.db, &key, &p.event_id, &result)?;
        self.effect = Some(effect);
        self.changed = Some(Change::Project(task.info.project_id));
        Ok(result)
    }
    pub(crate) fn cancel_task(&mut self, p: CancelTask) -> Result<Ack> {
        let run = load_run(self.db, &p.task_id, p.run_number)?;
        let (Some(thread_id), Some(turn_id)) = (run.thread_id, run.turn_id) else {
            return Err(Error::conflict(
                "stale_turn",
                "This attempt did not start a turn",
            ));
        };
        self.cancel(Cancel {
            request_id: p.request_id,
            thread_id,
            turn_id,
        })
    }
    pub(crate) fn task_runs(&self, p: TaskRunsQuery) -> Result<TaskRuns> {
        let limit = p.limit.unwrap_or(20);
        if !(1..=100).contains(&limit) {
            return Err(Error::invalid("Read 1 to 100 runs per page"));
        }
        let before = format!("{:020}", p.before.unwrap_or(u64::MAX));
        let mut stmt = self
            .db
            .conn
            .prepare("SELECT body FROM private WHERE kind=? AND id<? ORDER BY id DESC LIMIT ?")?;
        let mut rows = stmt.query(params![run_key(&p.task_id), before, limit as i64 + 1])?;
        let mut runs = Vec::<TaskRun>::new();
        while let Some(row) = rows.next()? {
            if runs.len() == limit {
                return Ok(TaskRuns {
                    before: runs.last().map(|r| r.run_number),
                    runs,
                });
            }
            let mut run: TaskRun = serde_json::from_str(&row.get::<_, String>(0)?)?;
            // Resolve the original turn rather than the latest thread status.
            // Startup recovery changes unfinished runs to interrupted.
            if let Some(id) = &run.turn_id {
                let turn: Turn = self.db.get("turn", id)?;
                if turn.owner_id != self.db.id() || run.thread_id.as_ref() != Some(&turn.thread_id)
                {
                    return Err(Error::internal());
                }
                run.status = turn.status;
                run.error = turn.error;
            }
            runs.push(run);
        }
        Ok(TaskRuns { runs, before: None })
    }
}

impl App {
    pub(crate) fn start_scheduler(self: &Arc<Self>, generation: String) {
        let weak = Arc::downgrade(self);
        let stop = self.shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _=stop.cancelled()=>break,
                    _=tokio::time::sleep(Duration::from_millis(500))=>{}
                }
                let Some(app) = weak.upgrade() else { break };
                let id = generation.clone();
                // One due occurrence per tick. Keep synchronous SQLite and
                // filesystem checks on the blocking pool.
                match tokio::task::spawn_blocking(move || app.tick(&id, now())).await {
                    Ok(Ok(false)) | Err(_) => break,
                    _ => {}
                }
            }
        });
    }

    fn tick(self: &Arc<Self>, generation: &str, at: u64) -> Result<bool> {
        let db = self.lock()?;
        if self.shutdown.is_cancelled() || enabled(&db)?.as_deref() != Some(generation) {
            return Ok(false);
        }
        let due: Option<String> = db
            .conn
            .query_row(
                "SELECT id FROM private WHERE kind='taskDue' AND CAST(body AS INTEGER)<=?
             ORDER BY CAST(body AS INTEGER), id LIMIT 1",
                [at.min(MAX_TIME) as i64],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = due else { return Ok(true) };
        let mut task = Stored::get(&db, &id)?;
        let t = &mut task.info;
        let TaskTrigger::Schedule { repeat, .. } = &t.trigger else {
            return Err(Error::internal());
        };
        let next = t
            .next_due_at
            .filter(|n| *n <= at && !t.paused)
            .ok_or_else(Error::internal)?;
        let (due, following) = slot(next, at, repeat.as_ref(), t.run_count);
        t.next_due_at = following;

        let tx = db.conn.unchecked_transaction()?;
        let (tx, start) = match task.launch(self, &db) {
            Ok(start) => (tx, Ok(start)),
            Err(err) => {
                // A failed validation or start may have written preparatory
                // state. Roll it back before recording this blocked attempt.
                tx.rollback()?;
                (db.conn.unchecked_transaction()?, Err(err))
            }
        };
        insert(
            &db,
            &format!("taskSlot:{id}"),
            &due.to_string(),
            &(task.info.run_count + 1),
        )?;
        task.record(&db, at, Some(due), None, start.as_ref().map(|(r, _)| r))?;
        tx.commit()?;
        if let Ok((_, effect)) = start {
            effect.run(self);
        }
        self.notify(Change::Project(task.info.project_id));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Providers, open};
    use serde_json::json;

    #[tokio::test]
    async fn replayed_ticks_rollback_and_coalesce_with_a_finite_attempt_cap() {
        // The real timer can never reach this synthetic fixture during the test.
        const DUE: u64 = 4_102_444_800_000;
        const STEP: u64 = 60_000;
        let root = tempfile::tempdir().unwrap();
        let (router, _, control) = open(
            &root.path().join("host"),
            "synthetic timer test",
            Providers::default(),
            None,
            false,
        )
        .await
        .unwrap();
        let app = control.0.upgrade().unwrap();
        let call = |name: &str, params| app.execute(app.owner, name, params).unwrap();
        let project = root.path().join("checkout");
        std::fs::create_dir(&project).unwrap();
        let project = call(
            "project.register",
            json!({"requestId":"p","path":project,"trusted":true}),
        );
        call(
            "task.configure",
            json!({"requestId":"enable","enabled":true}),
        );
        let generation = || enabled(&app.lock().unwrap()).unwrap().unwrap();
        let first = generation();
        let task = call(
            "task.create",
            json!({"requestId":"task","projectId":project["projectId"],"agent":"fake","prompt":"wait",
            "trigger":{"kind":"schedule","dueAt":DUE,"repeat":{"intervalSeconds":60,"maxRuns":2}}}),
        );
        let history = || call("task.runs", task.clone())["runs"].clone();
        call("task.configure", json!({"requestId":"off","enabled":false}));
        call("task.configure", json!({"requestId":"on","enabled":true}));
        let active = generation();
        assert!(!app.tick(&first, DUE).unwrap());
        assert!(app.tick(&active, DUE - 1).unwrap());
        assert_eq!(history(), json!([]));

        // Force a write failure after a launch was prepared. Even its thread,
        // due marker and run count must roll back. No effect may be published.
        app.lock()
            .unwrap()
            .conn
            .execute_batch(
                "CREATE TEMP TRIGGER no_history BEFORE INSERT ON private
             WHEN new.kind LIKE 'taskRun:%' BEGIN SELECT RAISE(ABORT,'fixture'); END",
            )
            .unwrap();
        let late = DUE + 47 * STEP + 500;
        assert!(app.tick(&active, late).is_err());
        assert_eq!(history(), json!([]));
        assert!(app.running.lock().unwrap().is_empty());
        assert_eq!(call("thread.list", json!({}))["threads"], json!([]));
        app.lock()
            .unwrap()
            .conn
            .execute_batch("DROP TRIGGER no_history")
            .unwrap();
        app.tick(&active, late).unwrap();
        app.tick(&active, late).unwrap();
        app.tick(&active, DUE).unwrap();
        let runs = history();
        assert_eq!(runs.as_array().unwrap().len(), 1);
        assert_eq!(runs[0]["dueAt"], DUE + 47 * STEP);
        assert_eq!(
            call("task.list", json!({}))["tasks"][0]["nextDueAt"],
            DUE + 48 * STEP
        );
        // The fake job is still active. The next slot is a visible failed
        // attempt, consuming the last run without creating a second thread.
        app.tick(&active, DUE + 48 * STEP).unwrap();
        app.tick(&active, DUE + 1000 * STEP).unwrap();
        let runs = history();
        assert_eq!(runs.as_array().unwrap().len(), 2);
        assert_eq!(runs[0]["error"], "busy");
        assert_eq!(runs[0]["status"], "failed");
        assert_eq!(
            call("thread.list", json!({}))["threads"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(call("task.list", json!({}))["tasks"][0]["nextDueAt"].is_null());
        control.shutdown().await;
        drop(router);
    }
}
