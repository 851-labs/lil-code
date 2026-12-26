//! Bind the public methods to their handlers in discovery order.
//! Signatures, permissions and examples live in miso_protocol::methods.

use super::{
    access, discovery,
    route::{Route, external, external_write, host_write, read, remote, write},
};
use crate::{
    accounts,
    commit::Pending,
    devices,
    devices::remote::{Command, login},
    error::{Error, Result},
    projects, tasks, terminal, threads,
};
use miso_protocol::methods;
use std::sync::LazyLock;

pub(super) fn method_by_name(name: &str) -> Result<&'static Route> {
    METHODS
        .iter()
        .find(|method| method.info.name == name)
        .ok_or_else(Error::unknown_method)
}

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
        read(methods::WORKSPACE_READ, |ctx, input| {
            let scope = ctx.scope();
            let shared = ctx.grant.unrestricted();
            Ok(miso_protocol::Workspace {
                cursor: ctx.app.journal.cursor(),
                projects: projects::list(ctx.db, ctx.grant, input)?.projects,
                accounts: if shared {
                    accounts::list(ctx.db, ctx.grant)?.accounts
                } else {
                    vec![]
                },
                agents: accounts::inspect::agents(&ctx.app.providers)?.agents,
                threads: scope
                    .threads(miso_protocol::ThreadsQuery {
                        project_id: None,
                        include_archived: true,
                    })?
                    .threads,
                sidebar: shared.then(|| scope.sidebar()).transpose()?,
            })
        }),
        read(methods::THREAD_LIST, |ctx, input| {
            ctx.scope().threads(input)
        }),
        read(methods::THREAD_READ, |ctx, input| {
            ctx.scope().snapshot(ctx.app, input)
        }),
        write(methods::THREAD_UPDATE, |ctx, input| {
            ctx.scope().update_thread(input)
        }),
        read(methods::SIDEBAR_READ, |ctx, _| ctx.scope().sidebar()),
        write(methods::SIDEBAR_GROUP, |ctx, input| {
            ctx.scope().group_threads(input)
        }),
        write(methods::SECTION_CREATE, |ctx, input| {
            ctx.scope().create_section(input)
        }),
        write(methods::SECTION_RENAME, |ctx, input| {
            ctx.scope().rename_section(input)
        }),
        write(methods::SECTION_MOVE, |ctx, input| {
            ctx.scope().move_section(input)
        }),
        write(methods::SECTION_DELETE, |ctx, input| {
            ctx.scope().delete_section(input)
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
        write(methods::REMOTE_LOGIN_START, |ctx, input| {
            login::start(ctx.app, ctx.db, input)
        }),
        read(methods::REMOTE_LOGIN_READ, |ctx, input| {
            login::read(ctx.app, ctx.db, input)
        }),
        write(methods::REMOTE_LOGIN_CANCEL, |ctx, input| {
            login::cancel(ctx.app, input)
        }),
        write(methods::QUESTION_DISMISS, |ctx, input| {
            ctx.scope().dismiss_question(&ctx.app.live, input)
        }),
        write(methods::QUESTION_RESPOND, |ctx, input| {
            ctx.scope().respond_question(&ctx.app.live, input)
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
