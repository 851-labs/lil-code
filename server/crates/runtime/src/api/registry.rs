//! A single table binds the typed protocol methods to this server's handlers.
//! Erase request types only after checking the handler signature. This keeps
//! the dispatcher independent of individual request and response types.

use super::{Local, access, decode, discovery};
use crate::{
    App, accounts,
    commit::{HostWrite, Pending},
    db::{Db, ReceiptKey},
    devices,
    devices::remote::Command,
    error::{Error, Result},
    projects, tasks, terminal, threads,
};
use lil_code_protocol::{
    Description, Grant, Info, Remote,
    methods::{self, Method},
};
use schemars::{JsonSchema, schema_for};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::sync::{Arc, LazyLock, MutexGuard};

type Read = dyn Fn(Local<'_>, Value) -> Result<Value> + Send + Sync;
type Write = dyn Fn(Local<'_>, Value) -> Result<Pending<Value>> + Send + Sync;
type External = dyn Fn(&Arc<App>, &Grant, Value) -> Result<Value> + Send + Sync;
type ExternalWrite = dyn Fn(&Arc<App>, MutexGuard<'_, Db>, &Grant, Value, &ReceiptKey<'_>) -> Result<Value>
    + Send
    + Sync;
type Forward = dyn Fn(Value) -> Result<(String, Command)> + Send + Sync;

pub(super) enum Handler {
    /// Reads hold the database guard but cannot schedule post-commit work.
    Read(Box<Read>),
    /// A write and its receipt share one transaction.
    Write(Box<Write>),
    /// Does slow I/O outside the guard. The handler rechecks its authority.
    External(Box<External>),
    /// The handler controls the guard, reserves the request and completes
    /// its receipt. Only network operations release the guard for I/O.
    ExternalWrite {
        run: Box<ExternalWrite>,
        uncertain: fn() -> Error,
    },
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

fn read<I, O>(
    method: Method<I, O>,
    handle: impl Fn(Local<'_>, I) -> Result<O> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::Read(Box::new(move |local, params| {
            let input = decode(params)?;
            let result = handle(local, input)?;
            Ok(serde_json::to_value(result)?)
        })),
    )
}

fn write<I, O>(
    method: Method<I, O>,
    handle: impl Fn(Local<'_>, I) -> Result<Pending<O>> + Send + Sync + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    Route::bind(
        method,
        Handler::Write(Box::new(move |local, params| {
            let input = decode(params)?;
            handle(local, input)?.encode()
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

fn external_write<I, O, F>(method: Method<I, O>, uncertain: fn() -> Error, handle: F) -> Route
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
        Handler::ExternalWrite {
            uncertain,
            run: Box::new(move |app, db, grant, params, key| {
                let result = handle(app, db, grant, decode(params)?, key)?;
                Ok(serde_json::to_value(result)?)
            }),
        },
    )
}

fn host_write<I, O>(
    method: Method<I, O>,
    uncertain: fn() -> Error,
    handle: impl Fn(&projects::checkout::Access<'_>, I, HostWrite<'_>) -> Result<O>
    + Send
    + Sync
    + 'static,
) -> Route
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    external_write(method, uncertain, move |app, db, grant, input, key| {
        let access = projects::checkout::Access {
            db: &db,
            grant,
            terminals: &app.terminals,
        };
        let write = HostWrite::new(app, &db, key, uncertain);
        handle(&access, input, write)
    })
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
        read(methods::SERVER_HELLO, |ctx, _| {
            Ok(discovery::hello(ctx.db.id(), ctx.app.net.is_some()))
        }),
        read(methods::API_LIST, |_, _| Ok(discovery::catalog())),
        read(methods::API_DESCRIBE, |_, input| discovery::describe(input)),
        write(methods::CLIENT_ISSUE, |ctx, input| {
            access::issue(&ctx.checkout(), input)
        }),
        write(methods::CLIENT_REVOKE, |ctx, input| {
            access::revoke(ctx.db, input)
        }),
        write(methods::PROJECT_REGISTER, |ctx, input| {
            projects::register(ctx.db, input)
        }),
        write(methods::PROJECT_BIND, |ctx, input| {
            projects::bind(ctx.db, input)
        }),
        write(methods::ACCOUNT_SAVE, |ctx, input| {
            accounts::save_account(ctx.db, input)
        }),
        write(methods::ACCOUNT_BIND, |ctx, input| {
            accounts::bind_account(ctx.db, input)
        }),
        read(methods::ACCOUNT_LIST, |ctx, _| {
            accounts::list(ctx.db, ctx.grant)
        }),
        write(methods::ACCOUNT_REMOVE, |ctx, input| {
            accounts::remove_account(ctx.db, input)
        }),
        read(methods::PREFERENCES_READ, |ctx, _| {
            accounts::preferences(ctx.db, ctx.grant)
        }),
        write(methods::PREFERENCES_SET, |ctx, input| {
            accounts::set_preference(ctx.db, input)
        }),
        write(methods::DEVICE_INVITE, |ctx, input| {
            devices::invite(ctx.app, ctx.db, input).map(Pending::new)
        }),
        external_write(methods::DEVICE_JOIN, Error::internal, devices::join),
        read(methods::DEVICE_LIST, |ctx, _| devices::list(ctx.db)),
        write(methods::DEVICE_REVOKE, |ctx, input| {
            devices::revoke_device(ctx.db, input)
        }),
        external(methods::AGENT_INSPECT, accounts::inspect::inspect_agent),
        read(methods::AGENT_LIST, |ctx, _| {
            accounts::inspect::agents(&ctx.app.providers)
        }),
        write(methods::PROJECT_UPDATE, |ctx, input| {
            projects::rename(ctx.db, input)
        }),
        write(methods::ATTACHMENT_UPLOAD, |ctx, input| {
            ctx.scope().upload_attachment(input)
        }),
        read(methods::ATTACHMENT_READ, |ctx, input| {
            ctx.scope().read_attachment(input)
        }),
        read(methods::SESSION_PREVIEW, |ctx, input| {
            ctx.session
                .ok_or_else(Error::internal)?
                .preview(ctx.db, input)
        }),
        write(methods::SESSION_IMPORT, |ctx, input| {
            ctx.session
                .ok_or_else(Error::internal)?
                .import(ctx.db, input)
        }),
        write(methods::THREAD_START, |ctx, input| {
            Ok(ctx.turns().start_thread(input)?.pending())
        }),
        read(methods::THREAD_LIST, |ctx, input| {
            ctx.scope().threads(input)
        }),
        read(methods::THREAD_READ, |ctx, input| {
            ctx.scope().snapshot(input)
        }),
        write(methods::THREAD_UPDATE, |ctx, input| {
            ctx.scope().update_thread(input)
        }),
        write(methods::TURN_START, |ctx, input| {
            Ok(ctx.turns().start_turn(input)?.pending())
        }),
        write(methods::QUEUE_ADD, |ctx, input| {
            ctx.scope().queue_add(input)
        }),
        read(methods::QUEUE_LIST, |ctx, input| {
            ctx.scope().queue_list(input)
        }),
        write(methods::QUEUE_UPDATE, |ctx, input| {
            ctx.scope().queue_update(input)
        }),
        write(methods::QUEUE_REMOVE, |ctx, input| {
            ctx.scope().queue_remove(input)
        }),
        write(methods::QUEUE_RESUME, |ctx, input| {
            ctx.scope().queue_resume(ctx.app, input)
        }),
        write(methods::TURN_STEER, |ctx, input| ctx.scope().steer(input)),
        write(methods::TURN_RETRY, |ctx, input| {
            ctx.turns().retry_turn(input)
        }),
        write(methods::THREAD_FORK, |ctx, input| {
            ctx.turns().fork_thread(input)
        }),
        write(methods::THREAD_REWIND, |ctx, input| {
            ctx.turns().rewind_thread(input)
        }),
        write(methods::SUBAGENT_START, |ctx, input| {
            ctx.turns().start_subagent(input)
        }),
        read(methods::SUBAGENT_LIST, |ctx, input| {
            ctx.scope().list_subagents(input)
        }),
        read(methods::SUBAGENT_WAIT, |ctx, input| {
            ctx.scope().wait_subagents(input)
        }),
        write(methods::SUBAGENT_CANCEL, |ctx, input| {
            ctx.scope().cancel_subagent(input)
        }),
        write(methods::TURN_CANCEL, |ctx, input| ctx.scope().cancel(input)),
        write(methods::APPROVAL_RESPOND, |ctx, input| {
            ctx.scope().answer(input)
        }),
        remote(methods::REMOTE_THREAD_START, Command::Thread),
        remote(methods::REMOTE_TURN_START, Command::Turn),
        remote(methods::REMOTE_TURN_CANCEL, Command::Cancel),
        remote(methods::REMOTE_APPROVAL_LIST, Command::List),
        remote(methods::REMOTE_APPROVAL_RESPOND, Command::Respond),
        read(methods::INTERACTION_READ, |ctx, input| {
            ctx.scope().interactions(input)
        }),
        write(methods::QUESTION_DISMISS, |ctx, input| {
            ctx.scope().dismiss_question(input)
        }),
        write(methods::QUESTION_RESPOND, |ctx, input| {
            ctx.scope().respond_question(input)
        }),
        read(methods::GIT_STATUS, |ctx, input| {
            ctx.checkout().git_status(input)
        }),
        read(methods::GIT_BRANCH_LIST, |ctx, input| {
            ctx.checkout().git_branches(input)
        }),
        host_write(
            methods::GIT_BRANCH_CREATE,
            projects::vcs::uncertain,
            |access, input, write| access.git_create(input, write),
        ),
        host_write(
            methods::GIT_BRANCH_SWITCH,
            projects::vcs::uncertain,
            |access, input, write| access.git_switch(input, write),
        ),
        host_write(
            methods::GIT_STAGE,
            projects::vcs::uncertain,
            |access, input, write| access.git_stage(input, write),
        ),
        host_write(
            methods::GIT_UNSTAGE,
            projects::vcs::uncertain,
            |access, input, write| access.git_unstage(input, write),
        ),
        host_write(
            methods::GIT_COMMIT,
            projects::vcs::uncertain,
            |access, input, write| access.git_commit(input, write),
        ),
        read(methods::CHANGES_DIFF, |ctx, input| {
            threads::review(ctx.db, ctx.grant, input)
        }),
        read(methods::FILE_LIST, |ctx, input| {
            ctx.checkout().list_files(input)
        }),
        read(methods::FILE_READ, |ctx, input| {
            ctx.checkout().read_file(input)
        }),
        read(methods::FILE_SEARCH, |ctx, input| {
            ctx.checkout().search_files(input)
        }),
        external_write(
            methods::FILE_WRITE,
            projects::files::uncertain,
            projects::files::write_file,
        ),
        read(methods::FILE_WATCH, |ctx, input| {
            ctx.checkout().watch_file(input)
        }),
        read(methods::CHANGES_PREVIEW, |ctx, input| {
            ctx.checkout().preview_restore(input)
        }),
        external_write(
            methods::CHANGES_RESTORE,
            projects::restore::uncertain,
            projects::restore::restore_file,
        ),
        read(methods::WORKTREE_LIST, |ctx, input| {
            ctx.checkout().managed_trees(input)
        }),
        host_write(
            methods::WORKTREE_REMOVE,
            projects::restore::worktree::uncertain,
            |access, input, write| access.remove_tree(input, write),
        ),
        external(methods::PULL_LIST, projects::pulls::list),
        external(methods::PULL_READ, projects::pulls::read),
        external_write(
            methods::PULL_CREATE,
            projects::pulls::uncertain,
            projects::pulls::create,
        ),
        write(methods::TERMINAL_OPEN, |ctx, input| {
            terminal::open(&ctx.checkout(), input)
        }),
        read(methods::TERMINAL_LIST, |ctx, input| {
            terminal::list(&ctx.checkout(), input)
        }),
        read(methods::TERMINAL_READ, |ctx, input| {
            terminal::read(&ctx.checkout(), input)
        }),
        write(methods::TERMINAL_INPUT, |ctx, input| {
            terminal::input(&ctx.checkout(), input)
        }),
        host_write(
            methods::TERMINAL_RESIZE,
            terminal::resize_uncertain,
            terminal::resize,
        ),
        write(methods::TERMINAL_CLOSE, |ctx, input| {
            terminal::close(&ctx.checkout(), input)
        }),
        read(methods::CLIENT_CURRENT, |ctx, _| Ok(ctx.grant.clone())),
        external(methods::MCP_DISCOVER, |app, grant, input| {
            app.mcp_discover(grant, input)
        }),
        write(methods::MCP_REGISTER, |ctx, input| {
            ctx.checkout().mcp_register(input)
        }),
        read(methods::MCP_LIST, |ctx, input| {
            ctx.checkout().mcp_list(input)
        }),
        external(methods::MCP_CALL, |app, grant, input| {
            app.mcp_call(grant, input)
        }),
        write(methods::MCP_REVOKE, |ctx, input| {
            ctx.checkout().mcp_revoke(input)
        }),
        external(methods::EXTENSION_LIST, |app, grant, input| {
            app.extension_list(grant, input)
        }),
        external(methods::EXTENSION_INSPECT, |app, grant, input| {
            app.extension_inspect(grant, input)
        }),
        write(methods::EXTENSION_ENABLE, |ctx, input| {
            ctx.checkout().extension_enable(input)
        }),
        write(methods::EXTENSION_REVOKE, |ctx, input| {
            ctx.checkout().extension_revoke(input)
        }),
        write(methods::TASK_CONFIGURE, |ctx, input| {
            tasks::configure(ctx.db, input)
        }),
        write(methods::TASK_CREATE, |ctx, input| {
            tasks::create(ctx.db, input)
        }),
        read(methods::TASK_LIST, |ctx, _| tasks::list(ctx.db)),
        write(methods::TASK_PAUSE, |ctx, input| {
            tasks::pause(ctx.db, input)
        }),
        write(methods::TASK_DELETE, |ctx, input| {
            tasks::delete(ctx.db, input)
        }),
        write(methods::TASK_TRIGGER, |ctx, input| {
            tasks::trigger(ctx.app, ctx.db, input)
        }),
        read(methods::TASK_RUNS, |ctx, input| tasks::runs(ctx.db, input)),
        write(methods::TASK_CANCEL, |ctx, input| {
            tasks::cancel(ctx.scope(), input)
        }),
        read(methods::PROJECT_LIST, |ctx, input| {
            projects::list(ctx.db, ctx.grant, input)
        }),
    ]
});
