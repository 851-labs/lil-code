//! A single table binds the typed protocol methods to this server's handlers.
//! Erase request types only after checking the handler signature. This keeps
//! the HTTP dispatcher independent of individual request and response types.

use super::{Call, decode};
use crate::{
    App,
    db::ReceiptKey,
    devices::remote::Command,
    error::{Error, Result},
};
use lil_code_protocol::{Description, Grant, Info, Remote, methods::*};
use schemars::{JsonSchema, schema_for};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::sync::{Arc, LazyLock};

pub(super) type Local = dyn Fn(&mut Call<'_>, Value) -> Result<Value> + Send + Sync;
type External = dyn Fn(&Arc<App>, &Grant, Value) -> Result<Value> + Send + Sync;
type ExternalWrite =
    dyn Fn(&Arc<App>, &Grant, Value, &ReceiptKey<'_>) -> Result<Value> + Send + Sync;
type Forward = dyn Fn(Value) -> Result<(String, Command)> + Send + Sync;

pub(super) enum Handler {
    /// Runs under the database guard. Mutations share a transaction with the receipt.
    Local(Box<Local>),
    /// Does slow I/O outside the guard. The handler rechecks its authority.
    External(Box<External>),
    /// Owns its own short transactions around a non-repeatable external write.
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

fn external_write<I, O>(
    method: Method<I, O>,
    handle: impl Fn(&Arc<App>, &Grant, I, &ReceiptKey<'_>) -> Result<O> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::ExternalWrite(Box::new(move |app, grant, params, key| {
            let result = handle(app, grant, decode(params)?, key)?;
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
        local(SERVER_HELLO, |call, input| call.hello(input)),
        local(API_LIST, |call, input| call.catalog(input)),
        local(API_DESCRIBE, |call, input| call.describe(input)),
        local(CLIENT_ISSUE, |call, input| call.issue(input)),
        local(CLIENT_REVOKE, |call, input| call.revoke(input)),
        local(PROJECT_REGISTER, |call, input| call.register(input)),
        local(PROJECT_BIND, |call, input| call.bind(input)),
        local(ACCOUNT_SAVE, |call, input| call.save_account(input)),
        local(ACCOUNT_BIND, |call, input| call.bind_account(input)),
        local(ACCOUNT_LIST, |call, input| call.accounts(input)),
        local(ACCOUNT_REMOVE, |call, input| call.remove_account(input)),
        local(PREFERENCES_READ, |call, input| call.preferences(input)),
        local(PREFERENCES_SET, |call, input| call.set_preference(input)),
        local(DEVICE_INVITE, |call, input| call.invite(input)),
        local(DEVICE_JOIN, |call, input| call.join(input)),
        local(DEVICE_LIST, |call, input| call.devices(input)),
        local(DEVICE_REVOKE, |call, input| call.revoke_device(input)),
        external(AGENT_INSPECT, crate::accounts::inspect::inspect_agent),
        local(AGENT_LIST, |call, input| call.agents(input)),
        local(PROJECT_UPDATE, |call, input| call.rename(input)),
        local(ATTACHMENT_UPLOAD, |call, input| {
            call.upload_attachment(input)
        }),
        local(ATTACHMENT_READ, |call, input| call.read_attachment(input)),
        local(SESSION_PREVIEW, |call, input| call.preview_session(input)),
        local(SESSION_IMPORT, |call, input| call.import_session(input)),
        local(THREAD_START, |call, input| call.start_thread(input)),
        local(THREAD_LIST, |call, input| call.threads(input)),
        local(THREAD_READ, |call, input| call.snapshot(input)),
        local(THREAD_UPDATE, |call, input| call.update_thread(input)),
        local(TURN_START, |call, input| call.start_turn(input)),
        local(QUEUE_ADD, |call, input| call.queue_add(input)),
        local(QUEUE_LIST, |call, input| call.queue_list(input)),
        local(QUEUE_UPDATE, |call, input| call.queue_update(input)),
        local(QUEUE_REMOVE, |call, input| call.queue_remove(input)),
        local(QUEUE_RESUME, |call, input| call.queue_resume(input)),
        local(TURN_STEER, |call, input| call.steer(input)),
        local(TURN_RETRY, |call, input| call.retry_turn(input)),
        local(THREAD_FORK, |call, input| call.fork_thread(input)),
        local(THREAD_REWIND, |call, input| call.rewind_thread(input)),
        local(SUBAGENT_START, |call, input| call.start_subagent(input)),
        local(SUBAGENT_LIST, |call, input| call.list_subagents(input)),
        local(SUBAGENT_WAIT, |call, input| call.wait_subagents(input)),
        local(SUBAGENT_CANCEL, |call, input| call.cancel_subagent(input)),
        local(TURN_CANCEL, |call, input| call.cancel(input)),
        local(APPROVAL_RESPOND, |call, input| call.answer(input)),
        remote(REMOTE_THREAD_START, Command::Thread),
        remote(REMOTE_TURN_START, Command::Turn),
        remote(REMOTE_TURN_CANCEL, Command::Cancel),
        remote(REMOTE_APPROVAL_LIST, Command::List),
        remote(REMOTE_APPROVAL_RESPOND, Command::Respond),
        local(INTERACTION_READ, |call, input| call.interactions(input)),
        local(QUESTION_DISMISS, |call, input| call.dismiss_question(input)),
        local(QUESTION_RESPOND, |call, input| call.respond_question(input)),
        local(GIT_STATUS, |call, input| call.git_status(input)),
        local(GIT_BRANCH_LIST, |call, input| call.git_branches(input)),
        local(GIT_BRANCH_CREATE, |call, input| call.git_create(input)),
        local(GIT_BRANCH_SWITCH, |call, input| call.git_switch(input)),
        local(GIT_STAGE, |call, input| call.git_stage(input)),
        local(GIT_UNSTAGE, |call, input| call.git_unstage(input)),
        local(GIT_COMMIT, |call, input| call.git_commit(input)),
        local(CHANGES_DIFF, |call, input| call.review(input)),
        local(FILE_LIST, |call, input| call.list_files(input)),
        local(FILE_READ, |call, input| call.read_file(input)),
        local(FILE_SEARCH, |call, input| call.search_files(input)),
        local(FILE_WRITE, |call, input| call.write_file(input)),
        local(FILE_WATCH, |call, input| call.watch_file(input)),
        local(CHANGES_PREVIEW, |call, input| call.preview_restore(input)),
        local(CHANGES_RESTORE, |call, input| call.restore_file(input)),
        local(WORKTREE_LIST, |call, input| call.managed_trees(input)),
        local(WORKTREE_REMOVE, |call, input| call.remove_tree(input)),
        external(PULL_LIST, crate::projects::pulls::list),
        external(PULL_READ, crate::projects::pulls::read),
        external_write(PULL_CREATE, crate::projects::pulls::create),
        local(TERMINAL_OPEN, |call, input| call.terminal_open(input)),
        local(TERMINAL_LIST, |call, input| call.terminal_list(input)),
        local(TERMINAL_READ, |call, input| call.terminal_read(input)),
        local(TERMINAL_INPUT, |call, input| call.terminal_input(input)),
        local(TERMINAL_RESIZE, |call, input| call.terminal_resize(input)),
        local(TERMINAL_CLOSE, |call, input| call.terminal_close(input)),
        local(CLIENT_CURRENT, |call, input| call.current(input)),
        external(MCP_DISCOVER, |app, grant, input| {
            app.mcp_discover(grant, input)
        }),
        local(MCP_REGISTER, |call, input| call.mcp_register(input)),
        local(MCP_LIST, |call, input| call.mcp_list(input)),
        external(MCP_CALL, |app, grant, input| app.mcp_call(grant, input)),
        local(MCP_REVOKE, |call, input| call.mcp_revoke(input)),
        external(EXTENSION_LIST, |app, grant, input| {
            app.extension_list(grant, input)
        }),
        external(EXTENSION_INSPECT, |app, grant, input| {
            app.extension_inspect(grant, input)
        }),
        local(EXTENSION_ENABLE, |call, input| call.extension_enable(input)),
        local(EXTENSION_REVOKE, |call, input| call.extension_revoke(input)),
        local(TASK_CONFIGURE, |call, input| call.configure_tasks(input)),
        local(TASK_CREATE, |call, input| call.create_task(input)),
        local(TASK_LIST, |call, input| call.list_tasks(input)),
        local(TASK_PAUSE, |call, input| call.pause_task(input)),
        local(TASK_DELETE, |call, input| call.delete_task(input)),
        local(TASK_TRIGGER, |call, input| call.trigger_task(input)),
        local(TASK_RUNS, |call, input| call.task_runs(input)),
        local(TASK_CANCEL, |call, input| call.cancel_task(input)),
        local(PROJECT_LIST, |call, input| call.projects(input)),
    ]
});
