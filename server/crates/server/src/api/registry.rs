//! A single table binds the typed protocol methods to this server's handlers.
//! Erase request types only after checking the handler signature. This keeps
//! the HTTP dispatcher independent of individual request and response types.

use super::{Call, decode};
use crate::{
    App,
    db::{Db, ReceiptKey},
    devices::remote::Command,
    error::{Error, Result},
};
use lil_code_protocol::{
    Description, Grant, Info, Remote,
    methods::{self, Method},
};
use schemars::{JsonSchema, schema_for};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::sync::{Arc, LazyLock, MutexGuard};

pub(super) type Local = dyn Fn(&mut Call<'_>, Value) -> Result<Value> + Send + Sync;
type External = dyn Fn(&Arc<App>, &Grant, Value) -> Result<Value> + Send + Sync;
type ExternalWrite = dyn Fn(&Arc<App>, MutexGuard<'_, Db>, &Grant, Value, &ReceiptKey<'_>) -> Result<Value>
    + Send
    + Sync;
type Forward = dyn Fn(Value) -> Result<(String, Command)> + Send + Sync;

pub(super) enum Handler {
    /// Runs under the database guard. Mutations share a transaction with the receipt.
    Local(Box<Local>),
    /// Does slow I/O outside the guard. The handler rechecks its authority.
    External(Box<External>),
    /// Checks preconditions under the original guard, then releases it for I/O.
    /// The handler commits its own receipt after the external write.
    ExternalWrite(Box<ExternalWrite>),
    /// Sends a typed command to its paired execution owner.
    Remote(Box<Forward>),
}

pub(super) struct Route {
    pub(super) info: Info,
    pub(super) example: Value,
    pub(super) run: Handler,
    #[cfg(test)]
    pub(super) accepts: fn(Value) -> bool,
    pub(super) schemas: fn() -> (Value, Value),
}

impl Route {
    fn bind<I, O>(method: Method<I, O>, run: Handler) -> Self
    where
        I: DeserializeOwned + JsonSchema,
        O: JsonSchema,
    {
        Self {
            info: method.info(),
            example: method.example(),
            run,
            #[cfg(test)]
            accepts: |value| decode::<I>(value).is_ok(),
            schemas: || (schema_for!(I).to_value(), schema_for!(O).to_value()),
        }
    }

    pub(super) fn describe(&self) -> Description {
        let (input_schema, result_schema) = (self.schemas)();
        Description {
            method: self.info.clone(),
            input_schema,
            result_schema,
            example: self.example.clone(),
        }
    }
}

fn local<I, O>(
    method: Method<I, O>,
    handle: impl Fn(&mut Call<'_>, I) -> Result<O> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::Local(Box::new(move |call, params| {
            let input = decode(params)?;
            let result = handle(call, input)?;
            Ok(serde_json::to_value(result)?)
        })),
    )
}

fn external<I, O>(
    method: Method<I, O>,
    handle: impl Fn(&Arc<App>, &Grant, I) -> Result<O> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::External(Box::new(move |app, grant, params| {
            let input = decode(params)?;
            let result = handle(app, grant, input)?;
            Ok(serde_json::to_value(result)?)
        })),
    )
}

fn external_write<I, O, F>(method: Method<I, O>, handle: F) -> Route
where
    F: Fn(&Arc<App>, MutexGuard<'_, Db>, &Grant, I, &ReceiptKey<'_>) -> Result<O>
        + Send
        + Sync
        + 'static,
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::ExternalWrite(Box::new(move |app, db, grant, params, key| {
            let result = handle(app, db, grant, decode(params)?, key)?;
            Ok(serde_json::to_value(result)?)
        })),
    )
}

fn remote<I, O>(
    method: Method<Remote<I>, O>,
    command: impl Fn(I) -> Command + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: JsonSchema,
{
    Route::bind(
        method,
        Handler::Remote(Box::new(move |params| {
            let request: Remote<I> = decode(params)?;
            Ok((request.owner_id, command(request.command)))
        })),
    )
}

pub(super) fn method_by_name(name: &str) -> Result<&'static Route> {
    METHODS
        .iter()
        .find(|method| method.info.name == name)
        .ok_or_else(Error::unknown_method)
}

// Keep the existing discovery order. Grouped definitions, permissions,
// examples and schemas live in lil_code_protocol::methods.
pub(super) static METHODS: LazyLock<Vec<Route>> = LazyLock::new(|| {
    vec![
        local(methods::SERVER_HELLO, |call, input| call.hello(input)),
        local(methods::API_LIST, |call, input| call.catalog(input)),
        local(methods::API_DESCRIBE, |call, input| call.describe(input)),
        local(methods::CLIENT_ISSUE, |call, input| call.issue(input)),
        local(methods::CLIENT_REVOKE, |call, input| call.revoke(input)),
        local(methods::PROJECT_REGISTER, |call, input| {
            call.register(input)
        }),
        local(methods::PROJECT_BIND, |call, input| call.bind(input)),
        local(methods::ACCOUNT_SAVE, |call, input| {
            call.save_account(input)
        }),
        local(methods::ACCOUNT_BIND, |call, input| {
            call.bind_account(input)
        }),
        local(methods::ACCOUNT_LIST, |call, input| call.accounts(input)),
        local(methods::ACCOUNT_REMOVE, |call, input| {
            call.remove_account(input)
        }),
        local(methods::PREFERENCES_READ, |call, input| {
            call.preferences(input)
        }),
        local(methods::PREFERENCES_SET, |call, input| {
            call.set_preference(input)
        }),
        local(methods::DEVICE_INVITE, |call, input| call.invite(input)),
        external_write(methods::DEVICE_JOIN, crate::devices::join),
        local(methods::DEVICE_LIST, |call, input| call.devices(input)),
        local(methods::DEVICE_REVOKE, |call, input| {
            call.revoke_device(input)
        }),
        external(
            methods::AGENT_INSPECT,
            crate::accounts::inspect::inspect_agent,
        ),
        local(methods::AGENT_LIST, |call, input| call.agents(input)),
        local(methods::PROJECT_UPDATE, |call, input| call.rename(input)),
        local(methods::ATTACHMENT_UPLOAD, |call, input| {
            call.upload_attachment(input)
        }),
        local(methods::ATTACHMENT_READ, |call, input| {
            call.read_attachment(input)
        }),
        local(methods::SESSION_PREVIEW, |call, input| {
            call.preview_session(input)
        }),
        local(methods::SESSION_IMPORT, |call, input| {
            call.import_session(input)
        }),
        local(methods::THREAD_START, |call, input| {
            call.start_thread(input)
        }),
        local(methods::THREAD_LIST, |call, input| call.threads(input)),
        local(methods::THREAD_READ, |call, input| call.snapshot(input)),
        local(methods::THREAD_UPDATE, |call, input| {
            call.update_thread(input)
        }),
        local(methods::TURN_START, |call, input| call.start_turn(input)),
        local(methods::QUEUE_ADD, |call, input| call.queue_add(input)),
        local(methods::QUEUE_LIST, |call, input| call.queue_list(input)),
        local(methods::QUEUE_UPDATE, |call, input| {
            call.queue_update(input)
        }),
        local(methods::QUEUE_REMOVE, |call, input| {
            call.queue_remove(input)
        }),
        local(methods::QUEUE_RESUME, |call, input| {
            call.queue_resume(input)
        }),
        local(methods::TURN_STEER, |call, input| call.steer(input)),
        local(methods::TURN_RETRY, |call, input| call.retry_turn(input)),
        local(methods::THREAD_FORK, |call, input| call.fork_thread(input)),
        local(methods::THREAD_REWIND, |call, input| {
            call.rewind_thread(input)
        }),
        local(methods::SUBAGENT_START, |call, input| {
            call.start_subagent(input)
        }),
        local(methods::SUBAGENT_LIST, |call, input| {
            call.list_subagents(input)
        }),
        local(methods::SUBAGENT_WAIT, |call, input| {
            call.wait_subagents(input)
        }),
        local(methods::SUBAGENT_CANCEL, |call, input| {
            call.cancel_subagent(input)
        }),
        local(methods::TURN_CANCEL, |call, input| call.cancel(input)),
        local(methods::APPROVAL_RESPOND, |call, input| call.answer(input)),
        remote(methods::REMOTE_THREAD_START, Command::Thread),
        remote(methods::REMOTE_TURN_START, Command::Turn),
        remote(methods::REMOTE_TURN_CANCEL, Command::Cancel),
        remote(methods::REMOTE_APPROVAL_LIST, Command::List),
        remote(methods::REMOTE_APPROVAL_RESPOND, Command::Respond),
        local(methods::INTERACTION_READ, |call, input| {
            call.interactions(input)
        }),
        local(methods::QUESTION_DISMISS, |call, input| {
            call.dismiss_question(input)
        }),
        local(methods::QUESTION_RESPOND, |call, input| {
            call.respond_question(input)
        }),
        local(methods::GIT_STATUS, |call, input| call.git_status(input)),
        local(methods::GIT_BRANCH_LIST, |call, input| {
            call.git_branches(input)
        }),
        local(methods::GIT_BRANCH_CREATE, |call, input| {
            call.git_create(input)
        }),
        local(methods::GIT_BRANCH_SWITCH, |call, input| {
            call.git_switch(input)
        }),
        local(methods::GIT_STAGE, |call, input| call.git_stage(input)),
        local(methods::GIT_UNSTAGE, |call, input| call.git_unstage(input)),
        local(methods::GIT_COMMIT, |call, input| call.git_commit(input)),
        local(methods::CHANGES_DIFF, |call, input| call.review(input)),
        local(methods::FILE_LIST, |call, input| call.list_files(input)),
        local(methods::FILE_READ, |call, input| call.read_file(input)),
        local(methods::FILE_SEARCH, |call, input| call.search_files(input)),
        external_write(methods::FILE_WRITE, crate::projects::files::write_file),
        local(methods::FILE_WATCH, |call, input| call.watch_file(input)),
        local(methods::CHANGES_PREVIEW, |call, input| {
            call.preview_restore(input)
        }),
        external_write(
            methods::CHANGES_RESTORE,
            crate::projects::restore::restore_file,
        ),
        local(methods::WORKTREE_LIST, |call, input| {
            call.managed_trees(input)
        }),
        local(methods::WORKTREE_REMOVE, |call, input| {
            call.remove_tree(input)
        }),
        external(methods::PULL_LIST, crate::projects::pulls::list),
        external(methods::PULL_READ, crate::projects::pulls::read),
        external_write(methods::PULL_CREATE, crate::projects::pulls::create),
        local(methods::TERMINAL_OPEN, |call, input| {
            call.terminal_open(input)
        }),
        local(methods::TERMINAL_LIST, |call, input| {
            call.terminal_list(input)
        }),
        local(methods::TERMINAL_READ, |call, input| {
            call.terminal_read(input)
        }),
        local(methods::TERMINAL_INPUT, |call, input| {
            call.terminal_input(input)
        }),
        local(methods::TERMINAL_RESIZE, |call, input| {
            call.terminal_resize(input)
        }),
        local(methods::TERMINAL_CLOSE, |call, input| {
            call.terminal_close(input)
        }),
        local(methods::CLIENT_CURRENT, |call, input| call.current(input)),
        external(methods::MCP_DISCOVER, |app, grant, input| {
            app.mcp_discover(grant, input)
        }),
        local(methods::MCP_REGISTER, |call, input| {
            call.mcp_register(input)
        }),
        local(methods::MCP_LIST, |call, input| call.mcp_list(input)),
        external(methods::MCP_CALL, |app, grant, input| {
            app.mcp_call(grant, input)
        }),
        local(methods::MCP_REVOKE, |call, input| call.mcp_revoke(input)),
        external(methods::EXTENSION_LIST, |app, grant, input| {
            app.extension_list(grant, input)
        }),
        external(methods::EXTENSION_INSPECT, |app, grant, input| {
            app.extension_inspect(grant, input)
        }),
        local(methods::EXTENSION_ENABLE, |call, input| {
            call.extension_enable(input)
        }),
        local(methods::EXTENSION_REVOKE, |call, input| {
            call.extension_revoke(input)
        }),
        local(methods::TASK_CONFIGURE, |call, input| {
            call.configure_tasks(input)
        }),
        local(methods::TASK_CREATE, |call, input| call.create_task(input)),
        local(methods::TASK_LIST, |call, input| call.list_tasks(input)),
        local(methods::TASK_PAUSE, |call, input| call.pause_task(input)),
        local(methods::TASK_DELETE, |call, input| call.delete_task(input)),
        local(methods::TASK_TRIGGER, |call, input| {
            call.trigger_task(input)
        }),
        local(methods::TASK_RUNS, |call, input| call.task_runs(input)),
        local(methods::TASK_CANCEL, |call, input| call.cancel_task(input)),
        local(methods::PROJECT_LIST, |call, input| call.projects(input)),
    ]
});
