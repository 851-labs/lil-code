use std::sync::{Arc, LazyLock, MutexGuard};

use crate::{
    App, Change,
    db::Db,
    error::{Error, Result},
    token, uid,
};
use axum::http::StatusCode;
use lil_code_protocol::*;
use rusqlite::{OptionalExtension, params};
use schemars::{JsonSchema, schema_for};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;

pub const MAX_BODY: usize = 1024 * 1024;
const VERSION: u8 = 1;

/// Offline reference for the methods compiled into this server binary.
/// The entries in both arrays share the order returned by `api.list`.
#[derive(Serialize)]
pub struct ApiReference {
    pub version: u8,
    pub methods: Vec<Info>,
    pub descriptions: Vec<Description>,
}

/// Export the same types and examples used by the HTTP handlers, without
/// unlocking a profile, opening a listener or contacting a provider.
pub fn api_reference() -> ApiReference {
    ApiReference {
        version: VERSION,
        methods: catalog().methods,
        descriptions: METHODS.iter().map(Method::describe).collect(),
    }
}

fn catalog() -> Catalog {
    Catalog {
        methods: METHODS.iter().map(|method| method.info.clone()).collect(),
    }
}

impl Method {
    fn describe(&self) -> Description {
        let (input_schema, result_schema) = (self.schemas)();
        Description {
            method: self.info.clone(),
            input_schema,
            result_schema,
            example: self.example.clone(),
        }
    }
}

pub struct Call<'a> {
    pub app: &'a Arc<App>,
    pub db: &'a Db,
    pub grant: &'a Grant,
    pub welcome: Option<crate::devices::Signed>,
    pub session: Option<crate::imports::Draft>,
    pub changed: Option<Change>,
    pub effect: Option<crate::threads::Effect>,
}
struct Method {
    info: Info,
    example: Value,
    #[cfg(test)]
    accepts: fn(Value) -> bool,
    schemas: fn() -> (Value, Value),
    run: Handler,
}
/// Operations that manage their own short transactions and may wait on I/O.
type External = fn(&Arc<App>, &Grant, Value, Option<blake3::Hash>) -> Result<Value>;
enum Handler {
    External(External),
    Local(fn(&mut Call<'_>, Value) -> Result<Value>),
    Remote(fn(Value) -> Result<(String, crate::remote::Command)>),
}

fn schemas<I: JsonSchema, O: JsonSchema>() -> (Value, Value) {
    (schema_for!(I).to_value(), schema_for!(O).to_value())
}
fn decode<I: DeserializeOwned>(value: Value) -> Result<I> {
    serde_json::from_value(value).map_err(|_| Error::invalid("Request does not match input schema"))
}
fn encode<O: Serialize>(out: O) -> Result<Value> {
    Ok(serde_json::to_value(out)?)
}
macro_rules! method {
    (@run $handler:ident,$input:ty=>$output:ty) => {
        Handler::Local(|ctx, params| {
            let result: $output = ctx.$handler(decode::<$input>(params)?)?;
            encode(result)
        })
    };
    (@run (App::$run:ident),$input:ty=>$output:ty) => {
        Handler::External(|app, grant, params, _| {
            let result: $output = app.$run(grant, decode::<$input>(params)?)?;
            encode(result)
        })
    };
    (@run ($module:ident::$run:ident),$input:ty=>$output:ty) => {
        Handler::External(|app, grant, params, hash| {
            let result: $output = crate::$module::$run(app, grant, decode::<$input>(params)?, hash)?;
            encode(result)
        })
    };
    (@run [$variant:ident],$input:ty=>$output:ty) => {
        Handler::Remote(|params| {
            let remote = decode::<$input>(params)?;
            Ok((remote.owner_id, crate::remote::Command::$variant(remote.command)))
        })
    };
    ($name:literal,$grant:literal,$write:literal,$summary:literal,$handler:tt,$input:ty=>$output:ty,$example:tt) => {
        Method {
            info: Info {
                name: $name.into(),
                summary: $summary.into(),
                grant: $grant.into(),
                mutation: $write,
            },
            example: json!($example),
            #[cfg(test)]
            accepts: |value| decode::<$input>(value).is_ok(),
            schemas: schemas::<$input, $output>,
            run: method!(@run $handler,$input=>$output),
        }
    };
}

// Every callable method and its discovery schemas share one typed dispatch entry.
static METHODS: LazyLock<Vec<Method>> = LazyLock::new(|| {
    vec![
        method!("server.hello","discover",false,"Get protocol version and limits",hello,Empty=>Hello,{}),
        method!("api.list","discover",false,"List installed methods",catalog,Empty=>Catalog,{}),
        method!("api.describe","discover",false,"Read one method's schemas and example",describe,Describe=>Description,{"method":"project.list"}),
        method!("client.issue","admin",true,"Grant limited API access to a client",issue,Issue=>Issued,{"requestId":"r1","scopes":["read"]}),
        method!("client.revoke","admin",true,"Invalidate a client token",revoke,Revoke=>Ack,{"requestId":"r2","clientId":"c1"}),
        method!("project.register","admin",true,"Register an existing local folder",register,Register=>ProjectId,{"requestId":"r3","path":"/tmp/demo","trusted":true}),
        method!("project.bind","admin",true,"Set this device's project path and trust",bind,Bind=>ProjectId,{"requestId":"r4","projectId":"p1","path":"/tmp/demo","trusted":true}),
        method!("account.save","admin",true,"Create or update a named account and optional portable API key",save_account,SaveAccount=>Account,{"requestId":"as1","agent":"codex","name":"Work"}),
        method!("account.bind","admin",true,"Use or disconnect the provider CLI login on this device",bind_account,BindAccount=>Account,{"requestId":"ab1","accountId":"a1","connected":true}),
        method!("account.list","read",false,"List named accounts without credentials",accounts,Empty=>Accounts,{}),
        method!("account.remove","admin",true,"Remove a named account and credential from the group",remove_account,RemoveAccount=>Ack,{"requestId":"ar1","accountId":"a1"}),
        method!("preferences.read","read",false,"Read shared theme, defaults and shortcuts",preferences,Empty=>Preferences,{}),
        method!("preferences.set","admin",true,"Update one shared preference or shortcut",set_preference,SetPreference=>Preferences,{"requestId":"ps1","key":"theme","value":"dark"}),
        method!("device.invite","admin",true,"Create a single-use five minute invitation with a QR code",invite,Invite=>Invitation,{"requestId":"invite-1"}),
        method!("device.join","admin",true,"Join a group as a full member",join,Join=>Ack,{"requestId":"join-1","code":"INVITATION"}),
        method!("device.list","admin",false,"Inspect paired devices and last successful exchange",devices,Empty=>Devices,{}),
        method!("device.revoke","admin",true,"Remove a paired device",revoke_device,RemoveDevice=>Ack,{"requestId":"remove-1","deviceId":"device-b"}),
        method!("agent.inspect","admin",false,"Inspect a local agent and optional account without starting a turn",(inspect::inspect_agent),InspectAgent=>AgentInspection,{"agent":"codex"}),
        method!("agent.list","read",false,"Discover configured agents",agents,Empty=>Agents,{}),
        method!("project.update","admin",true,"Rename a project",rename,ProjectUpdate=>ProjectId,{"requestId":"r5","projectId":"p1","name":"Demo"}),
        method!("attachment.upload","run",true,"Upload bounded UTF-8 text, PNG or JPEG to a project",upload_attachment,UploadAttachment=>AttachmentRef,{"requestId":"upload-1","projectId":"p1","name":"note.txt","mediaType":"text/plain","dataBase64":"SGVsbG8="}),
        method!("attachment.read","read",false,"Read one attachment and its standard base64 data",read_attachment,ReadAttachment=>Attachment,{"attachmentId":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}),
        method!("session.preview","admin",false,"Review the text of one selected native session before sharing",preview_session,PreviewSession=>SessionPreview,{"projectId":"p1","source":"codex","path":"2026/01/02/rollout-example.jsonl"}),
        method!("session.import","admin",true,"Share reviewed text as a read-only thread",import_session,ImportSession=>SessionImported,{"requestId":"import-1","projectId":"p1","source":"codex","path":"2026/01/02/rollout-example.jsonl","previewDigest":"digest-from-preview","confirmShared":true}),
        method!("thread.start","run",true,"Create a thread and send the first prompt",start_thread,StartThread=>Receipt,{"requestId":"start-1","projectId":"p1","agent":"fake","access":"edit","location":{"kind":"local"},"prompt":"ask"}),
        method!("thread.list","read",false,"List thread summaries",threads,ThreadsQuery=>Threads,{}),
        method!("thread.read","read",false,"Read a page of turns with items and pending decisions",snapshot,ThreadQuery=>Snapshot,{"threadId":"t1"}),
        method!("thread.update","run",true,"Pin or archive a thread",update_thread,ThreadUpdate=>Ack,{"requestId":"pin-1","threadId":"t1","pinned":true}),
        method!("turn.start","run",true,"Send a follow-up prompt",start_turn,StartTurn=>Receipt,{"requestId":"follow-1","threadId":"t1","prompt":"wait"}),
        method!("queue.add","run",true,"Append a prompt after the current turn",queue_add,QueueAdd=>QueueReceipt,{"requestId":"q1","threadId":"t1","turnId":"u1","prompt":"Run checks"}),
        method!("queue.list","read",false,"Read the local queue and steering status. Match named accounts with a run grant. Local sign-ins require the owner token",queue_list,QueueQuery=>QueueView,{"threadId":"t1"}),
        method!("queue.update","run",true,"Edit or move a pending prompt",queue_update,QueueUpdate=>Ack,{"requestId":"q2","threadId":"t1","queueId":"j1","position":1,"prompt":"Run tests"}),
        method!("queue.remove","run",true,"Remove a pending prompt",queue_remove,QueueRemove=>Ack,{"requestId":"q3","threadId":"t1","queueId":"j1"}),
        method!("queue.resume","run",true,"Start the paused head after inspecting the last turn",queue_resume,QueueResume=>Receipt,{"requestId":"q4","threadId":"t1","turnId":"u1","queueId":"j1"}),
        method!("turn.steer","run",true,"Submit input to a running fake or Codex turn",steer,SteerTurn=>SteerReceipt,{"requestId":"s1","threadId":"t1","turnId":"u1","prompt":"Focus on tests"}),
        method!("turn.retry","run",true,"Retry a selected prompt once on a new thread with fresh provider context",retry_turn,RetryTurn=>HistoryReceipt,{"requestId":"retry-1","threadId":"t1","turnId":"u1"}),
        method!("thread.fork","run",true,"Copy history through a turn without starting a run or restoring files",fork_thread,ForkThread=>HistoryReceipt,{"requestId":"fork-1","threadId":"t1","turnId":"u1"}),
        method!("thread.rewind","run",true,"Fork through a turn and archive the source without restoring files",rewind_thread,RewindThread=>HistoryReceipt,{"requestId":"rewind-1","threadId":"t1","turnId":"u1","expectedHeadTurnId":"u2"}),
        method!("subagent.start","run",true,"Start a read-only child using the running parent’s checkout, agent, account and model",start_subagent,StartSubagent=>Receipt,{"requestId":"child-1","parentThreadId":"t1","parentTurnId":"u1","agent":"fake","prompt":"Review the tests"}),
        method!("subagent.list","read",false,"Read child statuses and terminal results for a parent turn on its owner",list_subagents,ListSubagents=>Subagents,{"parentThreadId":"t1","parentTurnId":"u1"}),
        method!("subagent.wait","read",false,"Wait up to 30 seconds for child results, returning current statuses on timeout",wait_subagents,WaitSubagents=>Subagents,{"parentThreadId":"t1","parentTurnId":"u1","timeoutMs":10000}),
        method!("subagent.cancel","run",true,"Stop one matching child of a parent turn",cancel_subagent,CancelSubagent=>Ack,{"requestId":"stop-child-1","parentThreadId":"t1","parentTurnId":"u1","threadId":"t2","turnId":"u2"}),
        method!("turn.cancel","run",true,"Stop the named turn",cancel,Cancel=>Ack,{"requestId":"stop-1","threadId":"t1","turnId":"u2"}),
        method!("approval.respond","approve",true,"Answer a pending request once",answer,Respond=>Ack,{"requestId":"answer-1","threadId":"t1","turnId":"u1","approvalId":"a1","decision":"deny"}),
        method!("remote.thread.start","admin",true,"Start on a paired device using its local project binding",[Thread],Remote<StartThread> =>Receipt,{"ownerId":"device-b","requestId":"r-start","projectId":"p1","agent":"fake","prompt":"ask"}),
        method!("remote.turn.start","admin",true,"Send a follow-up to the live thread owner",[Turn],Remote<StartTurn> =>Receipt,{"ownerId":"device-b","requestId":"r-follow","threadId":"t1","prompt":"hello"}),
        method!("remote.turn.cancel","admin",true,"Stop the named turn on its owner",[Cancel],Remote<Cancel> =>Ack,{"ownerId":"device-b","requestId":"r-stop","threadId":"t1","turnId":"u1"}),
        method!("remote.approval.list","admin",false,"Read pending actions directly from the live thread owner",[List],Remote<ListApprovals> =>LiveApprovals,{"ownerId":"device-b","threadId":"t1"}),
        method!("remote.approval.respond","admin",true,"Answer one live approval on its owner",[Respond],Remote<Respond> =>Ack,{"ownerId":"device-b","requestId":"r-answer","threadId":"t1","turnId":"u1","approvalId":"a1","decision":"deny"}),
        method!("interaction.read","read",false,"Read a turn's plan, tool activity and current question",interactions,InteractionQuery=>InteractionSnapshot,{"threadId":"t1"}),
        method!("question.dismiss","run",true,"Decline one live question without granting tool permission",dismiss_question,DismissQuestion=>Ack,{"requestId":"dismiss-1","threadId":"t1","turnId":"u1","questionId":"q1"}),
        method!("question.respond","run",true,"Answer one pending question on the owner without granting tool access",respond_question,AnswerQuestion=>Ack,{"requestId":"question-1","threadId":"t1","turnId":"u1","questionId":"q1","answers":[{"fieldId":"1","value":"Brief"}]}),
        method!("git.status","git",false,"Inspect the local checkout and review its staged patch",git_status,GitQuery=>GitStatus,{"projectId":"p1"}),
        method!("git.branch.list","git",false,"List local branches and tips",git_branches,GitQuery=>GitBranches,{"projectId":"p1"}),
        method!("git.branch.create","git",true,"Create a local branch at HEAD without switching",git_create,GitBranchChange=>Ack,{"requestId":"gc1","projectId":"p1","expectedState":"STATE","name":"topic"}),
        method!("git.branch.switch","git",true,"Switch a clean checkout to a local branch",git_switch,GitBranchChange=>Ack,{"requestId":"gs1","projectId":"p1","expectedState":"STATE","name":"topic"}),
        method!("git.stage","git",true,"Stage only the selected paths",git_stage,GitSelection=>Ack,{"requestId":"gs2","projectId":"p1","expectedState":"STATE","paths":["README.md"]}),
        method!("git.unstage","git",true,"Unstage selected paths without changing working files",git_unstage,GitSelection=>Ack,{"requestId":"gu1","projectId":"p1","expectedState":"STATE","paths":["README.md"]}),
        method!("git.commit","git",true,"Commit the reviewed index locally with an explicit identity",git_commit,GitCommit=>GitCommitted,{"requestId":"gc2","projectId":"p1","expectedState":"STATE","message":"Update docs","authorName":"Example","authorEmail":"example@example.invalid"}),
        method!("changes.diff","read",false,"Read a saved patch after a turn",review,Review=>Patch,{"threadId":"t1"}),
        method!("file.list","fileRead",false,"List one checkout directory",list_files,ListFiles=>FileList,{"projectId":"p1","path":"src"}),
        method!("file.read","fileRead",false,"Read a versioned UTF-8 file",read_file,ReadFile=>FileText,{"projectId":"p1","path":"src/lib.rs"}),
        method!("file.search","fileRead",false,"Find lines containing literal text",search_files,SearchFiles=>FileMatches,{"projectId":"p1","query":"fn main"}),
        method!("file.write","fileWrite",true,"Replace an existing text file at a known version",write_file,WriteFile=>FileSaved,{"requestId":"save-1","projectId":"p1","path":"src/lib.rs","version":"VERSION_FROM_READ","text":"pub mod api;\n"}),
        method!("file.watch","fileRead",false,"Poll a text file for changes since a known version",watch_file,WatchFile=>FileState,{"projectId":"p1","path":"src/lib.rs","version":"VERSION_FROM_READ"}),
        method!("changes.preview","git",false,"Preview reverting one reviewed file",preview_restore,PreviewRestore=>RestorePreview,{"projectId":"p1","threadId":"t1","turnId":"u1","path":"demo.txt"}),
        method!("changes.restore","git",true,"Restore the reviewed working file after checking its state",restore_file,RestoreFile=>Ack,{"requestId":"restore-1","projectId":"p1","threadId":"t1","turnId":"u1","path":"demo.txt","expectedState":"s1"}),
        method!("worktree.list","git",false,"Inspect managed worktrees on this host",managed_trees,ManagedQuery=>ManagedList,{"projectId":"p1"}),
        method!("worktree.remove","git",true,"Remove one verified clean inactive worktree",remove_tree,RemoveTree=>Ack,{"requestId":"cleanup-1","projectId":"p1","threadId":"t1","expectedState":"s1"}),
        method!("pull.list","admin",false,"List recent open GitHub pull requests",(pulls::list),ListPulls=>PullList,{"projectId":"p1","repository":"example/sample"}),
        method!("pull.read","admin",false,"Inspect a GitHub pull request, checks and review comments",(pulls::read),ReadPull=>PullDetails,{"projectId":"p1","repository":"example/sample","number":42}),
        method!("pull.create","admin",true,"Open a GitHub pull request from an already-pushed reviewed branch",(pulls::create),CreatePull=>PublishedPull,{"requestId":"pr1","projectId":"p1","repository":"example/sample","base":"main","head":"topic","expectedHead":"0123456789abcdef0123456789abcdef01234567","title":"Publish reviewed change","draft":true,"publish":true}),
        method!("terminal.open","terminal",true,"Open a native shell with this host user's full permissions",terminal_open,OpenTerminal=>Terminal,{"requestId":"shell-1","projectId":"p1","columns":80,"rows":24}),
        method!("terminal.list","terminal",false,"List accessible local shells and their exit status",terminal_list,ListTerminals=>Terminals,{}),
        method!("terminal.read","terminal",false,"Read raw PTY bytes from an absolute byte cursor",terminal_read,ReadTerminal=>TerminalOutput,{"terminalId":"s1","cursor":0}),
        method!("terminal.input","terminal",true,"Queue raw PTY input encoded as standard base64",terminal_input,TerminalInput=>Ack,{"requestId":"input-1","terminalId":"s1","dataBase64":"cHdkCg=="}),
        method!("terminal.resize","terminal",true,"Resize the PTY in columns and rows",terminal_resize,ResizeTerminal=>Ack,{"requestId":"size-1","terminalId":"s1","columns":120,"rows":40}),
        method!("terminal.close","terminal",true,"Terminate this shell group and forget its replay buffer",terminal_close,CloseTerminal=>Ack,{"requestId":"close-1","terminalId":"s1"}),
        method!("client.current","discover",false,"Read this client's current grants",current,Empty=>Grant,{}),
        method!("mcp.discover","admin",false,"Run a reviewed local MCP program in a temporary sandbox and inspect its tools",(App::mcp_discover),McpDiscover=>McpCatalog,{"projectId":"p1","executable":"/opt/tools/outline","access":"isolated"}),
        method!("mcp.register","admin",true,"Pin a local MCP program and approve selected tools",mcp_register,McpRegister=>McpServer,{"requestId":"m1","projectId":"p1","name":"outline","executable":"/opt/tools/outline","access":"isolated","programDigest":"digest","tools":[{"name":"headings","version":"revision","inputSchema":{"type":"object"}}]}),
        method!("mcp.list","mcp",false,"List locally approved tools in a trusted project",mcp_list,McpList=>McpServers,{"projectId":"p1"}),
        method!("mcp.call","mcp",false,"Run an approved read-only MCP tool in a fresh sandbox",(App::mcp_call),McpCall=>McpResult,{"projectId":"p1","serverId":"s1","tool":"headings","arguments":{}}),
        method!("mcp.revoke","admin",true,"Remove a local MCP registration or one approved tool",mcp_revoke,McpRevoke=>Ack,{"requestId":"m2","projectId":"p1","serverId":"s1"}),
        method!("extension.list","extension",false,"List skills and plugin metadata in a trusted project",(App::extension_list),ExtensionList=>Extensions,{"projectId":"p1"}),
        method!("extension.inspect","extension",false,"Read a skill or inspect plugin requirements without executing code",(App::extension_inspect),ExtensionInspect=>ExtensionContent,{"projectId":"p1","path":".agents/skills/review/SKILL.md"}),
        method!("extension.enable","admin",true,"Expose a reviewed local extension version to this project's clients",extension_enable,ExtensionEnable=>Ack,{"requestId":"e1","projectId":"p1","path":".agents/skills/review/SKILL.md","digest":"reviewed-digest"}),
        method!("extension.revoke","admin",true,"Withdraw project access to one local extension",extension_revoke,ExtensionRevoke=>Ack,{"requestId":"e2","projectId":"p1","path":".agents/skills/review/SKILL.md"}),
        method!("task.configure","admin",true,"Enable or disable task dispatch on this profile",configure_tasks,ConfigureTasks=>Ack,{"requestId":"config","enabled":false}),
        method!("task.create","admin",true,"Define a local scheduled or event task",create_task,CreateTask=>TaskId,{"requestId":"create","projectId":"p1","agent":"fake","prompt":"Summarize","trigger":{"kind":"schedule","dueAt":2000000000000u64},"paused":true}),
        method!("task.list","admin",false,"Inspect profile opt-in and local task definitions",list_tasks,Empty=>Tasks,{}),
        method!("task.pause","admin",true,"Pause or resume future dispatches",pause_task,PauseTask=>Ack,{"requestId":"pause","taskId":"k1","paused":true}),
        method!("task.delete","admin",true,"Delete a definition and retain its run history",delete_task,DeleteTask=>Ack,{"requestId":"delete","taskId":"k1"}),
        method!("task.trigger","admin",true,"Send one named event to a local task",trigger_task,TriggerTask=>TaskReceipt,{"requestId":"event","taskId":"k1","eventType":"build.done","eventId":"build-20"}),
        method!("task.runs","admin",false,"Read recent run status, newest first",task_runs,TaskRunsQuery=>TaskRuns,{"taskId":"k1"}),
        method!("task.cancel","admin",true,"Cancel the exact turn started by a task run",cancel_task,CancelTask=>Ack,{"requestId":"cancel","taskId":"k1","runNumber":1}),
        method!("project.list","read",false,"List projects with local paths and trust",projects,Empty=>Projects,{}),
    ]
});
fn method_by_name(name: &str) -> Result<&'static Method> {
    METHODS.iter().find(|m| m.info.name == name).ok_or(Error(
        StatusCode::NOT_FOUND,
        "method_not_found",
        "Unknown method",
    ))
}

pub(crate) fn owner_grant() -> Grant {
    Grant {
        client_id: "owner".into(),
        scopes: vec!["admin".into()],
        project_id: None,
        account_id: None,
    }
}

pub fn authenticate(db: &Db, owner: &[u8; 32], hash: &[u8; 32]) -> Result<Grant> {
    if bool::from(owner.ct_eq(hash)) {
        return Ok(owner_grant());
    }
    db.local::<Grant>("client", &blake3::Hash::from_bytes(*hash).to_string())?
        .ok_or_else(Error::auth)
}
impl App {
    pub fn execute(self: &Arc<Self>, auth: [u8; 32], name: &str, params: Value) -> Result<Value> {
        let db = self.lock()?;
        let grant = authenticate(&db, &self.owner, &auth)?;
        self.dispatch(db, grant, name, params)
    }
    pub(crate) fn dispatch<'a>(
        self: &'a Arc<Self>,
        mut db: MutexGuard<'a, Db>,
        grant: Grant,
        name: &str,
        params: Value,
    ) -> Result<Value> {
        if self.shutdown.is_cancelled() {
            return Err(Error::conflict("stopping", "Server is stopping"));
        }
        // Keep service maintenance from stopping between short database
        // transactions in one accepted request, including remote I/O.
        let _dispatch = self
            .dispatches
            .try_read()
            .map_err(|_| crate::threads::busy())?;
        let method = method_by_name(name)?;
        if !grant.allows(&method.info.grant) {
            return Err(Error::forbidden());
        }
        // Check the owner and project before opening any file. Release the DB
        // for bounded disk I/O, then recheck trust and receipts under the lock.
        let session = if let Some(source) = crate::imports::select(&db, name, &params)? {
            drop(db);
            let draft = source.read()?;
            db = self.lock()?;
            if self.shutdown.is_cancelled() {
                return Err(Error::conflict("stopping", "Server is stopping"));
            }
            Some(draft)
        } else {
            None
        };
        if !method.info.mutation {
            let run = match method.run {
                Handler::Local(run) => run,
                Handler::External(run) => {
                    drop(db);
                    return run(self, &grant, params, None);
                }
                Handler::Remote(parse) => return self.forward(db, parse(params)?, None),
            };
            let mut call = Call {
                db: &db,
                app: self,
                grant: &grant,
                changed: None,
                effect: None,
                welcome: None,
                session,
            };
            return run(&mut call, params);
        }
        let request = params
            .get("requestId")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty() && s.len() <= 128)
            .ok_or(Error::invalid("Provide requestId of 1 to 128 bytes"))?
            .to_owned();
        let hash = blake3::hash(&zeroize::Zeroizing::new(serde_json::to_vec(&(
            name, &params,
        ))?));
        let saved = db
            .conn
            .query_row(
                "SELECT fingerprint,result FROM receipts WHERE client=? AND request=?",
                params![grant.client_id, request],
                |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((h, value)) = saved {
            if h != hash.as_bytes() {
                return Err(Error::conflict(
                    "request_conflict",
                    "This requestId already has different parameters",
                ));
            }
            if value == "null" && name == "pull.create" {
                return Err(crate::pulls::uncertain());
            }
            return Ok(serde_json::from_str(&value)?);
        }
        // A join or remote command drops the database lock to contact a peer.
        // These reservations belong only to this profile's local owner.
        if grant.client_id == "owner" {
            for kind in ["joining", "forwarded"] {
                let reserved: Option<[u8; 32]> = db.local(kind, &request)?;
                if reserved.is_some_and(|digest| digest != *hash.as_bytes()) {
                    return Err(Error::conflict(
                        "request_conflict",
                        "This requestId is reserved for another command",
                    ));
                }
            }
        }
        let run = match method.run {
            Handler::Local(run) => run,
            Handler::External(run) => {
                drop(db);
                return run(self, &grant, params, Some(hash));
            }
            Handler::Remote(parse) => {
                return self.forward(db, parse(params)?, Some((&request, hash.as_bytes())));
            }
        };
        let _pairing;
        let welcome = if name == "device.join" {
            let input = decode::<Join>(params.clone())?;
            _pairing = self
                .pairing
                .try_lock()
                .map_err(|_| crate::threads::busy())?;
            crate::devices::can_join(&db)?;
            let id = db.id();
            db.remember("joining", &request, hash.as_bytes())?;
            drop(db);
            let signed =
                tokio::runtime::Handle::current().block_on(self.redeem(&id, input.code))?;
            db = self.lock()?;
            Some(signed)
        } else {
            if name == "device.invite" {
                _pairing = self
                    .pairing
                    .try_lock()
                    .map_err(|_| crate::threads::busy())?;
            }
            None
        };
        let tx = db.conn.unchecked_transaction()?;
        let mut call = Call {
            db: &db,
            app: self,
            grant: &grant,
            changed: None,
            effect: None,
            welcome,
            session,
        };
        let out = run(&mut call, params)?;
        if name == "device.join" {
            tx.execute(
                "DELETE FROM private WHERE kind='joining' AND id=?",
                [&request],
            )?;
        }
        tx.execute(
            "INSERT INTO receipts VALUES(?,?,?,?)",
            params![
                grant.client_id,
                request,
                hash.as_bytes(),
                serde_json::to_string(&out)?
            ],
        )?;
        tx.commit()?;
        if let Some(effect) = call.effect {
            effect.run(self)
        }
        if let Some(change) = call.changed {
            self.notify(change)
        }
        Ok(out)
    }
}

impl Call<'_> {
    fn current(&self, _: Empty) -> Result<Grant> {
        Ok(self.grant.clone())
    }
    fn hello(&self, _: Empty) -> Result<Hello> {
        let mut capabilities = vec![
            "sse".into(),
            "newWorktree".into(),
            "approvals".into(),
            "terminals".into(),
            "promptQueue".into(),
            "turnSteer".into(),
            "attachments".into(),
            "interactions".into(),
            "localTasks".into(),
        ];
        if self.app.net.is_some() {
            capabilities.push("directSync".into());
            capabilities.push("remoteCommands".into())
        }
        Ok(Hello {
            version: VERSION,
            device_id: self.db.id(),
            max_request_bytes: MAX_BODY,
            capabilities,
        })
    }
    fn catalog(&self, _: Empty) -> Result<Catalog> {
        Ok(catalog())
    }
    fn describe(&self, p: Describe) -> Result<Description> {
        Ok(method_by_name(&p.method)?.describe())
    }
    fn issue(&mut self, p: Issue) -> Result<Issued> {
        if p.scopes.is_empty() {
            return Err(Error::invalid("Choose at least one client permission"));
        }
        if p.scopes.iter().any(|scope| {
            matches!(
                scope,
                Scope::FileRead
                    | Scope::FileWrite
                    | Scope::Git
                    | Scope::Terminal
                    | Scope::Mcp
                    | Scope::Extension
            )
        }) {
            let project = p
                .project_id
                .as_deref()
                .ok_or_else(|| Error::invalid("Checkout access requires projectId"))?;
            crate::checkout::resolve(self, project, None, false)?;
        }
        if p.scopes.contains(&Scope::Terminal) != p.allow_host_shell {
            return Err(Error::invalid(
                "Choose allowHostShell only when granting full host-user shell access",
            ));
        }
        if let Some(id) = &p.project_id {
            self.db.get::<Project>("project", id)?;
        }
        if let Some(id) = &p.account_id {
            if p.project_id.is_none() || !p.scopes.contains(&Scope::Run) {
                return Err(Error::invalid(
                    "Provider execution requires a project and run scope",
                ));
            }
            crate::accounts::agent(self.db, id)?;
        }
        let token = token();
        let client_id = uid();
        let hash = blake3::hash(token.as_bytes()).to_string();
        self.db.remember(
            "client",
            &hash,
            &Grant {
                client_id: client_id.clone(),
                scopes: p
                    .scopes
                    .into_iter()
                    .map(|s| s.as_str().to_owned())
                    .collect(),
                project_id: p.project_id,
                account_id: p.account_id,
            },
        )?;
        self.db.remember("clientId", &client_id, &hash)?;
        Ok(Issued { token, client_id })
    }
    fn revoke(&mut self, p: Revoke) -> Result<Ack> {
        let hash = self
            .db
            .local::<String>("clientId", &p.client_id)?
            .ok_or_else(Error::missing)?;
        self.db
            .conn
            .execute("DELETE FROM private WHERE kind='client' AND id=?", [hash])?;
        self.terminal_effect(crate::terminal::Effect::Revoke(p.client_id));
        self.changed = Some(Change::Access);
        Ok(Ack { ok: true })
    }
    fn register(&mut self, p: Register) -> Result<ProjectId> {
        let path = self.folder(&p.path)?;
        let name = p.name.unwrap_or_else(|| {
            std::path::Path::new(&path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
        if name.trim().is_empty() || name.len() > 200 {
            return Err(Error::invalid("Choose a short nonempty project name"));
        }
        for project in self.db.list::<Project>("project")? {
            if self
                .db
                .local::<Binding>("binding", &project.project_id)?
                .is_some_and(|b| b.path == path)
            {
                return Err(Error::conflict(
                    "already_registered",
                    "Use project.bind to update a registered folder",
                ));
            }
        }
        let project_id = uid();
        self.db.put(
            "project",
            &project_id,
            &Project {
                project_id: project_id.clone(),
                name,
            },
        )?;
        self.set_binding(project_id, path, p.trusted)
    }
    fn bind(&mut self, p: Bind) -> Result<ProjectId> {
        self.db.get::<Project>("project", &p.project_id)?;
        crate::threads::ensure_idle(self.db, &p.project_id)?;
        self.set_binding(p.project_id, self.folder(&p.path)?, p.trusted)
    }
    fn folder(&self, path: &str) -> Result<String> {
        let p = std::path::Path::new(path);
        if !p.is_absolute() {
            return Err(Error::invalid("An absolute directory path is required"));
        }
        let p = p
            .canonicalize()
            .map_err(|_| Error::invalid("Cannot open that directory"))?;
        if !p.is_dir() || crate::sandbox::overlaps(&p, &self.db.profile).unwrap_or(true) {
            return Err(Error::invalid(
                "Choose a directory outside the server profile",
            ));
        }
        p.into_os_string()
            .into_string()
            .map_err(|_| Error::invalid("Expected UTF-8 path"))
    }
    fn set_binding(
        &mut self,
        project_id: String,
        path: String,
        trusted: bool,
    ) -> Result<ProjectId> {
        let identity = crate::threads::identity(std::path::Path::new(&path))?;
        let previous = self.db.local::<Binding>("binding", &project_id)?;
        if previous.is_some_and(|b| b.trusted != trusted || b.path != path)
            || self
                .db
                .local::<(u64, u64)>("bindingIdentity", &project_id)?
                != Some(identity)
        {
            self.terminal_effect(crate::terminal::Effect::Rebind(project_id.clone()));
            // Checkout permissions apply to a specific trusted binding.
            // Reissuing a mixed grant is explicit even if a path is reused.
            self.db.conn.execute(
                "DELETE FROM private WHERE kind='client' AND json_extract(body,'$.projectId')=?1
                 AND EXISTS (SELECT 1 FROM json_each(body,'$.scopes')
                             WHERE value NOT IN ('read','run','approve'))",
                [&project_id],
            )?;
        }
        self.db
            .remember("bindingIdentity", &project_id, &identity)?;
        self.db
            .remember("binding", &project_id, &Binding { path, trusted })?;
        self.changed = Some(Change::Project(project_id.clone()));
        Ok(ProjectId { project_id })
    }
    fn projects(&self, _: Empty) -> Result<Projects> {
        let mut projects = vec![];
        for p in self.db.list::<Project>("project")? {
            if !self.grant.permits(&p.project_id) {
                continue;
            }
            let b = self.db.local::<Binding>("binding", &p.project_id)?;
            projects.push(ProjectView {
                project_id: p.project_id,
                name: p.name,
                trusted: b.as_ref().is_some_and(|v| v.trusted),
                path: b.map(|v| v.path),
            });
        }
        Ok(Projects { projects })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_discovered_method_has_valid_schemas_and_a_typed_example() {
        let mut names = BTreeSet::new();
        for m in METHODS.iter() {
            assert!(names.insert(&m.info.name));
            let (input, result) = (m.schemas)();
            assert_eq!(input["type"], "object", "{}", m.info.name);
            assert_eq!(result["type"], "object", "{}", m.info.name);
            assert!((m.accepts)(m.example.clone()), "{}", m.info.name);
            assert_eq!(m.info.mutation, m.example.get("requestId").is_some());
            assert_eq!(
                m.info.mutation,
                input["required"]
                    .as_array()
                    .is_some_and(|fields| fields.iter().any(|field| field == "requestId"))
            );
        }
    }

    #[test]
    fn public_samples_match_serde_and_the_runtime_registry() {
        let discovery: Value =
            serde_json::from_str(include_str!("../fixtures/discovery.json")).unwrap();
        let thread: Value = serde_json::from_str(include_str!("../fixtures/thread.json")).unwrap();
        for request in discovery["requests"].as_array().unwrap() {
            let method = method_by_name(request["method"].as_str().unwrap()).unwrap();
            assert!((method.accepts)(request["params"].clone()));
        }
        for name in [
            "thread.start",
            "approval.respond",
            "turn.start",
            "turn.cancel",
        ] {
            let m = method_by_name(name).unwrap();
            assert!((m.accepts)(thread[name].clone()));
            assert_eq!(thread[name], m.example);
        }
        fn check<T: DeserializeOwned + Serialize>(value: &Value) {
            let typed: T = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(&serde_json::to_value(typed).unwrap(), value);
        }
        check::<Failure>(&discovery["unauthorized"]);
        check::<Projects>(&discovery["project.list"]);
        check::<Receipt>(&thread["receipt"]);
        check::<Snapshot>(&thread["thread.read"]);
        check::<Patch>(&thread["changes.diff"]);
        check::<Refresh>(&json!({}));
        check::<Refresh>(&json!({"projectId":"p1"}));
    }
}
