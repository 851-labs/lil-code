//! A dedicated Codex App Server v2 stdio connection per turn. Only the native
//! thread ID survives the worker. No provider frame is a public API event.
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path};

use crate::interaction::Tools;
use anyhow::{Context, Result, bail, ensure};
use futures_util::future::BoxFuture;
use lil_code_protocol::{QuestionField, QuestionOption, ToolKind, ToolOutcome, ToolProgress};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Event, Interrupted, Peer, Task, native_codex};

const QUESTION: &str = "item/tool/requestUserInput";
const COMMAND: &str = "item/commandExecution/requestApproval";
const FILE: &str = "item/fileChange/requestApproval";
const MAX_PENDING: usize = 2 * 1024 * 1024;

fn id(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .context("Invalid Codex ID")
}

// A native request ID can be a string or a number and can also happen to be
// equal to one of our own RPC IDs. Check for a method before matching a reply.
pub(super) async fn rpc(
    io: &mut Peer,
    n: u64,
    method: &str,
    params: Value,
    mut early: Option<&mut VecDeque<Value>>,
) -> Result<Value> {
    io.send(json!({"id":n,"method":method,"params":params}))
        .await?;
    let mut bytes = 0;
    loop {
        let frame = io.recv().await?;
        if io.native_login {
            native_codex::validate_frame(&frame, early.is_some())?;
        }
        if frame.get("method").is_none() {
            ensure!(frame["id"] == n, "Unexpected Codex request ID");
            if frame["error"]["code"] == -32000 && method == "account/login/start" {
                bail!("reauth_required");
            }
            if io.native_login && method == "thread/resume" && frame.get("error").is_some() {
                bail!("resume_unavailable");
            }
            ensure!(
                frame.get("error").is_none() && frame["result"].is_object(),
                "Unexpected or failed Codex response"
            );
            return Ok(frame["result"].clone());
        }
        if frame["method"] == "account/login/completed" {
            ensure!(
                frame["params"]["success"] == true,
                "Codex authentication failed"
            );
        } else if let Some(queue) = &mut early {
            // A turn's output can precede the acknowledgement containing its
            // real ID. Never surface or approve these frames until matched.
            bytes += serde_json::to_vec(&frame)?.len();
            ensure!(
                bytes <= MAX_PENDING && queue.len() < 512,
                "Codex pre-ack backlog exceeded"
            );
            queue.push_back(frame);
        } else if frame.get("id").is_some() {
            io.send(refuse(&frame)).await?;
        }
    }
}

pub(super) async fn run(io: &mut Peer, task: &Task) -> Result<()> {
    rpc(
        io,
        1,
        "initialize",
        json!({
            "clientInfo":{"name":"lil_code","title":"Lil Code","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
        }),
        None,
    )
    .await?;
    io.send(json!({"method":"initialized","params":{}})).await?;

    // Native mode uses only the provider-managed login. The key path
    // checks ephemeral storage before delivering an account key via stdin.
    let config = rpc(io, 2, "config/read", json!({"cwd":task.cwd}), None).await?;
    let model = if task.native_login {
        Some(native_codex::select_model(io, task, &config).await?)
    } else {
        let config = &config["config"];
        ensure!(
            config["cli_auth_credentials_store"] == "ephemeral"
                && config["openai_base_url"].is_null()
                && config["model_providers"]["openai"].is_null(),
            "Untrusted Codex configuration"
        );
        ensure!(!task.credential.is_empty(), "Missing Codex API key");
        let login = rpc(
            io,
            3,
            "account/login/start",
            json!({"type":"apiKey","apiKey":task.credential.as_str()}),
            None,
        )
        .await?;
        ensure!(
            login["type"] == "apiKey",
            "Unexpected Codex authentication method"
        );

        task.model.clone()
    };
    let policy = if task.native_login {
        "never"
    } else {
        "on-request"
    };
    let mut options = json!({
        "cwd":task.cwd,"model":model,"modelProvider":"openai",
        "approvalPolicy":policy,"approvalsReviewer":"user",
        "sandbox": if task.edit { "workspace-write" } else { "read-only" },
        "useSearchMcp":false
    });
    let method = if let Some(saved) = &task.session {
        options["threadId"] = json!(saved);
        if task.native_login {
            options["excludeTurns"] = json!(true);
        }
        "thread/resume"
    } else {
        options["allowProviderModelFallback"] = json!(false);
        if task.native_login {
            options["environments"] = json!([]);
            options["developerInstructions"] =
                json!("Respond in text only. Tools, commands and the project are unavailable.");
        }
        "thread/start"
    };
    let opened = rpc(io, 4, method, options, None).await?;
    let thread = id(&opened["thread"]["id"])?;
    ensure!(
        task.session.as_deref().is_none_or(|s| s == thread),
        "Codex resumed a different session"
    );
    ensure!(
        opened["modelProvider"] == "openai"
            && model
                .as_ref()
                .is_none_or(|model| opened["model"] == model.as_str())
            && opened["cwd"] == json!(task.cwd)
            && matches_sandbox(&opened["sandbox"], task.edit, &task.cwd)
            && opened["approvalPolicy"] == policy
            && opened["approvalsReviewer"] == "user",
        "Codex changed the requested policy"
    );
    if task.native_login {
        native_codex::verify_thread(
            io,
            thread,
            task,
            model.as_deref().context("model_unavailable")?,
        )
        .await?;
    }
    io.event(Event::Session(thread.to_owned())).await?;
    let sandbox = if task.edit {
        json!({"type":"workspaceWrite","networkAccess":false,"writableRoots":[task.cwd],
               "excludeTmpdirEnvVar":true,"excludeSlashTmp":true})
    } else {
        json!({"type":"readOnly","networkAccess":false})
    };
    let mut early = VecDeque::new();
    let mut input = vec![json!({"type":"text","text":task.prompt})];
    input.extend(
        task.image_urls
            .iter()
            .map(|url| json!({"type":"image","url":url})),
    );
    let mut params = json!({
        "threadId":thread,"input":input,
        "cwd":task.cwd,"sandboxPolicy":sandbox,"approvalPolicy":policy,
        "approvalsReviewer":"user"
    });
    if task.native_login {
        params["environments"] = json!([]);
        params["model"] = json!(model);
    }
    if let Some(level) = task.effort {
        params["effort"] = json!(level);
    }
    let started = rpc(io, 5, "turn/start", params, Some(&mut early)).await?;
    let turn = id(&started["turn"]["id"])?;
    consume(io, task, thread, turn, early).await
}

fn matches_sandbox(sandbox: &Value, edit: bool, cwd: &Path) -> bool {
    let expected = if edit { "workspaceWrite" } else { "readOnly" };
    sandbox["type"] == expected
        && sandbox["networkAccess"] == false
        && sandbox.get("writableRoots").is_none_or(|roots| {
            roots.as_array().is_some_and(|paths| {
                paths
                    .iter()
                    .all(|p| edit && p.as_str().is_some_and(|s| Path::new(s) == cwd))
            })
        })
}

fn decision(id: &Value, accept: bool) -> Value {
    json!({"id":id,"result":{"decision":if accept {"accept"} else {"decline"}}})
}

fn refuse(frame: &Value) -> Value {
    let id = &frame["id"];
    let result = match frame["method"].as_str() {
        Some(COMMAND | FILE) => return decision(id, false),
        Some("item/permissions/requestApproval") => json!({"permissions":{},"scope":"turn"}),
        Some(QUESTION) => json!({"answers":{}}),
        Some("item/tool/call") => json!({"success":false,"contentItems":[]}),
        Some("mcpServer/elicitation/request") => {
            json!({"action":"decline","content":null,"_meta":null})
        }
        _ => return json!({"id":id,"error":{"code":-32601,"message":"Unsupported request"}}),
    };
    json!({"id":id,"result":result})
}

// Reject changes outside the checkout, including a move destination or an
// existing symlink. The OS sandbox remains the enforcement boundary.
fn in_checkout(cwd: &Path, raw: &Value) -> bool {
    let Some(path) = raw.as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    let absolute = cwd.join(path);
    let Ok(relative) = absolute.strip_prefix(cwd) else {
        return false;
    };
    let mut prefix = cwd.to_owned();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return false;
        };
        prefix.push(part);
        match prefix.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return false,
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return false,
            _ => {}
        }
    }
    prefix != cwd
}

// Only ask about one concrete operation. Network prompts can authorize other
// queued requests, and a grantRoot can persist for the entire session.
fn action(method: &str, p: &Value, cwd: &Path, item: &Value) -> Option<Value> {
    if id(&p["itemId"]).ok()? != id(&item["id"]).ok()?
        || item["status"] != "inProgress"
        || !p.as_object()?.iter().all(|(name, value)| {
            value.is_null()
                || matches!(
                    name.as_str(),
                    "threadId"
                        | "turnId"
                        | "itemId"
                        | "startedAtMs"
                        | "reason"
                        | "availableDecisions"
                )
                || (method == COMMAND
                    && matches!(
                        name.as_str(),
                        "command"
                            | "cwd"
                            | "kind"
                            | "approvalId"
                            | "commandActions"
                            | "proposedExecpolicyAmendment"
                            | "proposedNetworkPolicyAmendments"
                    ))
        })
        || !(p["reason"].is_null() || p["reason"].is_string())
        || (!p["availableDecisions"].is_null()
            && !p["availableDecisions"]
                .as_array()?
                .iter()
                .any(|v| v == "accept"))
    {
        return None;
    }
    let mut action = match method {
        COMMAND
            if item["type"] == "commandExecution"
                && (p["kind"].is_null() || p["kind"] == "command")
                && p["command"] == item["command"]
                && p["cwd"] == item["cwd"] =>
        {
            let command = p["command"].as_str().filter(|c| !c.trim().is_empty())?;
            json!({"kind":"command","command":command,"cwd":p["cwd"]})
        }
        FILE if item["type"] == "fileChange" => {
            json!({"kind":"fileChange","changes":item["changes"],"cwd":cwd})
        }
        _ => return None,
    };
    action["scope"] = json!("once");
    action["reason"] = p["reason"].clone();
    (action.to_string().len() <= 64 * 1024 && valid_paths(cwd, &action)).then_some(action)
}

// Recheck after the human decision in case a path became a symlink meanwhile.
fn valid_paths(cwd: &Path, action: &Value) -> bool {
    if !cwd.is_dir() || cwd.canonicalize().ok().as_deref() != Some(cwd) {
        return false;
    }
    match action["kind"].as_str() {
        Some("command") => action["cwd"].as_str().is_some_and(|dir| {
            let path = Path::new(dir);
            path.is_absolute() && (path == cwd || in_checkout(cwd, &action["cwd"])) && path.is_dir()
        }),
        Some("fileChange") => action["changes"].as_array().is_some_and(|changes| {
            !changes.is_empty()
                && changes.iter().all(|change| {
                    in_checkout(cwd, &change["path"])
                        && ["move_path", "movePath"].iter().all(|name| {
                            let target = &change["kind"][*name];
                            target.is_null() || in_checkout(cwd, target)
                        })
                        && change["diff"].is_string()
                        && matches!(
                            change["kind"]["type"].as_str(),
                            Some("add" | "update" | "delete")
                        )
                })
        }),
        _ => false,
    }
}

struct Pending {
    id: Value,
    item: Value,
    action: Value,
    decision: BoxFuture<'static, Result<bool>>,
}

// Item IDs can be reused across a replacement start, a patch update or a
// second callback. Withdraw the local request before sending any response.
fn invalidate(pending: &mut Option<Pending>, item: &str) -> Option<Value> {
    if pending.as_ref()?.item == item {
        let id = pending.take()?.id;
        return Some(decision(&id, false));
    }
    None
}

// A malformed replacement must not leave the previous preview usable.
fn item_id<'a>(method: &str, p: &'a Value) -> Result<Option<&'a str>> {
    let nested = p["item"].get("id").map(id).transpose()?;
    let direct = p.get("itemId").map(id).transpose()?;
    ensure!(
        nested.is_none() || direct.is_none() || nested == direct,
        "Ambiguous Codex item ID"
    );
    match method {
        "item/started" | "item/completed" => {
            ensure!(nested.is_some(), "Missing Codex item ID");
        }
        "item/fileChange/patchUpdated" => {
            ensure!(direct.is_some(), "Missing Codex patch ID");
        }
        _ => {}
    }
    Ok(nested.or(direct))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Input {
    thread_id: String,
    turn_id: String,
    item_id: String,
    questions: Vec<InputField>,
    auto_resolution_ms: Option<u64>,
    #[serde(rename = "isBlocking")]
    _blocking: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct InputField {
    id: String,
    header: String,
    question: String,
    #[serde(default)]
    is_other: bool,
    #[serde(default)]
    is_secret: bool,
    options: Option<Vec<QuestionOption>>,
}

struct PendingQuestion {
    id: Value,
    item: String,
    reply: BoxFuture<'static, Result<Value>>,
}

// Codex also routes some MCP permission requests through requestUserInput.
// Reject both known approval namespaces and permission choices. Never convert
// a permission request or a secret prompt into a general-purpose question.
// See openai/codex 1009efd5 core/src/mcp_tool_call.rs:1755,2083,2555.
fn ordinary(field: &InputField) -> bool {
    !field.is_secret
        && !field.id.starts_with("mcp_tool_call_approval")
        && !field.id.starts_with("codex-mcp-conversation-grant-")
        && !field
            .header
            .trim()
            .eq_ignore_ascii_case("Approve app tool call?")
        && !field.options.iter().flatten().any(|o| {
            let label = o.label.trim().to_ascii_lowercase();
            matches!(label.as_str(), "allow" | "accept" | "approve") || label.starts_with("allow ")
        })
}

fn question(io: &mut Peer, request: &Value, params: &Value) -> Option<PendingQuestion> {
    if params.to_string().len() > 64 * 1024 {
        return None;
    }
    let input: Input = serde_json::from_value(params.clone()).ok()?;
    if input.thread_id.is_empty()
        || input.turn_id.is_empty()
        || input.item_id.is_empty()
        || input.item_id.len() > 256
        || !(1..=3).contains(&input.questions.len())
    {
        return None;
    }
    let mut names = Vec::new();
    let mut fields = Vec::new();
    for q in input.questions {
        if !ordinary(&q) || q.id.trim().is_empty() || q.id.len() > 256 || names.contains(&q.id) {
            return None;
        }
        names.push(q.id);
        fields.push(QuestionField {
            field_id: names.len().to_string(),
            header: q.header,
            question: q.question,
            allow_text: q.is_other || q.options.is_none(),
            options: q.options.unwrap_or_default(),
        });
    }
    let visible = fields.iter().flat_map(|field| {
        [&field.header, &field.question].into_iter().chain(
            field
                .options
                .iter()
                .flat_map(|option| [&option.label, &option.description]),
        )
    });
    if !io.metadata.allows(&io.key, visible) {
        return None;
    }
    let future = io
        .output
        .sink
        .clone()
        .ask(fields, input.auto_resolution_ms, io.key.clone());
    Some(PendingQuestion {
        id: request.clone(),
        item: input.item_id,
        reply: Box::pin(async move {
            let mut replies = serde_json::Map::new();
            if let Some(answers) = future.await? {
                for (name, answer) in names.into_iter().zip(answers) {
                    replies.insert(name, json!({"answers":[answer.value]}));
                }
            }
            Ok(json!({"answers":replies}))
        }),
    })
}

fn tool_kind(item: &Value) -> Option<ToolKind> {
    Some(match item["type"].as_str()? {
        "commandExecution" => ToolKind::Command,
        "fileChange" => ToolKind::FileChange,
        "mcpToolCall" => ToolKind::Mcp,
        "dynamicToolCall" => ToolKind::Dynamic,
        "webSearch" => ToolKind::Search,
        _ => return None,
    })
}

async fn consume(
    io: &mut Peer,
    task: &Task,
    thread: &str,
    turn: &str,
    mut early: VecDeque<Value>,
) -> Result<()> {
    let mut pending: Option<Pending> = None;
    let mut question_pending: Option<PendingQuestion> = None;
    let mut tools = Tools::default();
    let mut requests = HashSet::new();
    let mut text = HashMap::new();
    let mut items = HashMap::new();
    let mut buffered = 0usize;
    let mut inbox = io.output.inbox();
    let mut steering: Option<crate::queue::Delivery> = None;
    loop {
        let frame = if let Some(queued) = early.pop_front() {
            queued
        } else if let Some(ask) = &mut pending {
            tokio::select! {
                biased;
                incoming=io.recv()=>incoming?,
                answer=&mut ask.decision=>{
                    let allow = answer? && valid_paths(&task.cwd, &ask.action);
                    io.send(decision(&ask.id, allow)).await?;
                    pending=None;
                    continue
                }
            }
        } else if let Some(ask) = &mut question_pending {
            tokio::select! {
                biased;
                incoming=io.recv()=>incoming?,
                result=&mut ask.reply=>{
                    io.send(json!({"id":ask.id,"result":result?})).await?;
                    question_pending=None;
                    continue
                }
            }
        } else {
            tokio::select! {
                biased;
                incoming=io.recv()=>incoming?,
                delivery=inbox.next(), if steering.is_none()=>{
                    let delivery=delivery?;
                    if !task.credential.is_empty() && delivery.prompt.contains(task.credential.as_str()) {
                        io.output.steered(&delivery,false)?;
                        continue;
                    }
                    io.send(json!({"id":delivery.id,"method":"turn/steer","params":{
                        "threadId":thread,"expectedTurnId":turn,
                        "input":[{"type":"text","text":delivery.prompt}]
                    }})).await?;
                    steering=Some(delivery);
                    continue;
                }
            }
        };
        if task.native_login {
            native_codex::validate_frame(&frame, true)?;
        }
        if frame.get("method").is_none()
            && let Some(delivery) = steering.take()
        {
            ensure!(
                frame["id"] == delivery.id
                    && frame.get("error").is_some() != frame.get("result").is_some(),
                "Unexpected steering response"
            );
            let accepted = frame.get("error").is_none();
            if accepted {
                let result = &frame["result"];
                ensure!(
                    result["turnId"] == turn && result.get("threadId").is_none_or(|v| v == thread),
                    "Wrong steering target"
                );
            }
            io.output.steered(&delivery, accepted)?;
            continue;
        }
        let method = frame["method"].as_str().context("Expected Codex method")?;
        ensure!(
            frame.get("result").is_none() && frame.get("error").is_none(),
            "Ambiguous Codex message"
        );
        let p = &frame["params"];
        let ours = p["threadId"] == thread;
        // Each start supplies a single-use preview. Any subsequent update
        // matching either shape of item ID consumes it, even an unknown one.
        let preview = if ours
            && p["turnId"] == turn
            && let Some(item) = item_id(method, p)?
        {
            if question_pending.as_ref().is_some_and(|q| q.item == item)
                && let Some(previous) = question_pending.take()
            {
                let request = previous.id.clone();
                drop(previous);
                if method != "item/completed" {
                    io.send(json!({"id":request,"result":{"answers":{}}}))
                        .await?;
                }
            }
            if let Some(decline) = invalidate(&mut pending, item)
                && method != "item/completed"
            {
                io.send(decline).await?;
            }
            items.remove(item)
        } else {
            None
        };
        if let Some(request) = frame.get("id") {
            ensure!(
                id(request).is_ok() || request.is_i64() || request.is_u64(),
                "Invalid Codex request ID"
            );
            ensure!(
                requests.len() < 2048 && requests.insert(request.to_string()),
                "Duplicate or excessive Codex requests"
            );
            if pending.is_none()
                && question_pending.is_none()
                && method == QUESTION
                && ours
                && p["turnId"] == turn
                && let Some(prompt) = question(io, request, p)
            {
                question_pending = Some(prompt);
            } else if pending.is_none()
                && question_pending.is_none()
                && task.edit
                && let Some(item) = preview
                && let Some(action) = action(method, p, &task.cwd, &item)
            {
                pending = Some(Pending {
                    id: request.clone(),
                    item: p["itemId"].clone(),
                    decision: Box::pin(io.approve(action.clone())),
                    action,
                });
            } else {
                io.send(refuse(&frame)).await?;
            }
            continue;
        }
        if !ours {
            continue;
        }
        match method {
            "thread/closed" => bail!("Codex thread closed"),
            "serverRequest/resolved"
                if question_pending
                    .as_ref()
                    .is_some_and(|q| q.id == p["requestId"]) =>
            {
                question_pending = None;
            }
            "serverRequest/resolved"
                if pending.as_ref().is_some_and(|a| a.id == p["requestId"]) =>
            {
                // Dropping the decision future withdraws the local request.
                pending = None;
            }
            "turn/completed" => {
                if id(&p["turn"]["id"])? != turn {
                    continue;
                }
                return match p["turn"]["status"].as_str() {
                    Some("completed") => Ok(()),
                    Some("interrupted") => Err(Interrupted.into()),
                    _ => bail!("Codex turn failed or ended unexpectedly"),
                };
            }
            _ if p["turnId"] != turn => continue,
            "turn/plan/updated" => {
                io.plan(
                    serde_json::from_value(p["explanation"].clone())?,
                    serde_json::from_value(p["plan"].clone())?,
                )?;
            }
            "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                tools.update(&io.output.sink, id(&p["itemId"])?, ToolProgress::Output)?;
            }
            "item/mcpToolCall/progress" => {
                tools.update(&io.output.sink, id(&p["itemId"])?, ToolProgress::Working)?;
            }
            "item/fileChange/patchUpdated" => {
                tools.update(&io.output.sink, id(&p["itemId"])?, ToolProgress::Changed)?;
            }
            "item/agentMessage/delta" => {
                let delta = p["delta"].as_str().context("Invalid text delta")?;
                if !delta.is_empty() {
                    ensure!(text.len() < 512, "Too many active Codex messages");
                    buffered += delta.len();
                    ensure!(buffered <= MAX_PENDING, "Codex item backlog exceeded");
                    text.entry(id(&p["itemId"])?.to_owned())
                        .or_insert_with(String::new)
                        .push_str(delta);
                    io.event(Event::Text(delta.to_owned())).await?;
                }
            }
            "item/started" => {
                let item = &p["item"];
                let native = id(&item["id"])?;
                if let Some(kind) = tool_kind(item) {
                    tools.start(&io.output.sink, native, kind)?;
                }
                if task.edit
                    && matches!(
                        item["type"].as_str(),
                        Some("fileChange" | "commandExecution")
                    )
                {
                    ensure!(
                        items.len() < 16 && item.to_string().len() <= MAX_PENDING,
                        "Codex preview backlog exceeded"
                    );
                    items.insert(native.to_owned(), item.clone());
                }
            }
            "item/completed" => {
                let item = &p["item"];
                if tool_kind(item).is_some() {
                    let outcome = match item["status"].as_str() {
                        Some("completed") => ToolOutcome::Completed,
                        Some("declined") => ToolOutcome::Declined,
                        Some("failed") => ToolOutcome::Failed,
                        _ => ToolOutcome::Interrupted,
                    };
                    tools.end(&io.output.sink, id(&item["id"])?, outcome)?;
                }
                match item["type"].as_str() {
                    Some("agentMessage") => {
                        let seen = text.remove(id(&item["id"])?).unwrap_or_default();
                        buffered -= seen.len();
                        let final_text = item["text"].as_str().context("Invalid agent message")?;
                        let tail = final_text
                            .strip_prefix(&seen)
                            .context("Codex revised emitted text")?;
                        if !tail.is_empty() {
                            io.event(Event::Text(tail.to_owned())).await?;
                        }
                    }
                    Some("commandExecution" | "mcpToolCall" | "dynamicToolCall" | "fileChange") => {
                        let text = tool_text(item);
                        if !text.is_empty() {
                            io.event(Event::Tool(text)).await?;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

// Provider payloads include raw arguments, paths, arbitrary nested metadata
// and sometimes an entire error object. Keep only explicit text output.
fn tool_text(item: &Value) -> String {
    let mut text = item["aggregatedOutput"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    for parts in [&item["result"]["content"], &item["contentItems"]] {
        for part in parts.as_array().into_iter().flatten() {
            if matches!(part["type"].as_str(), Some("text" | "inputText"))
                && let Some(body) = part["text"].as_str()
            {
                text.push_str(body);
            }
        }
    }
    if text.len() > 64 * 1024 {
        text.truncate(text.floor_char_boundary(64 * 1024));
        text.push_str("\n[truncated]");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_concrete_once_only_commands_reach_the_user() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().canonicalize().unwrap();
        let item = json!({"type":"commandExecution","status":"inProgress","id":"one","command":"make test","cwd":cwd});
        let request = json!({"command":"make test","cwd":cwd,"itemId":"one","availableDecisions":["accept","decline"]});
        assert_eq!(
            action(COMMAND, &request, &cwd, &item).unwrap()["command"],
            "make test"
        );
        for (field, value) in [
            ("command", json!("")),
            ("command", json!("changed")),
            ("itemId", json!("other")),
            ("kind", json!("writeStdin")),
            ("environmentId", json!("other")),
            ("unknownScope", json!("session")),
            ("availableDecisions", json!(["acceptForSession", "decline"])),
            ("availableDecisions", json!({"unknown":true})),
            ("cwd", json!("/")),
            ("networkApprovalContext", json!({"host":"example.test"})),
            ("additionalPermissions", json!({"network":{"enabled":true}})),
        ] {
            let mut p = request.clone();
            p[field] = value;
            assert!(action(COMMAND, &p, &cwd, &item).is_none(), "{field}");
        }
        assert!(action("future/requestApproval", &request, &cwd, &item).is_none());
        assert!(action(COMMAND, &request, &cwd, &Value::Null).is_none());
        for (field, value) in [
            ("status", "completed"),
            ("type", "fileChange"),
            ("cwd", "/"),
        ] {
            let mut changed = item.clone();
            changed[field] = json!(value);
            assert!(
                action(COMMAND, &request, &cwd, &changed).is_none(),
                "{field}"
            );
        }
    }

    #[test]
    fn file_grants_need_a_matching_patch_in_the_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().canonicalize().unwrap();
        std::os::unix::fs::symlink("/", cwd.join("escape")).unwrap();
        let request = json!({"itemId":"one"});
        let mut item = json!({"type":"fileChange","status":"inProgress","id":"one"});
        assert!(action(FILE, &request, &cwd, &item).is_none());
        for (file, target, ok) in [
            ("src/new.rs", None, true),
            ("escape/etc/passwd", None, false),
            ("../sibling", None, false),
            ("a", Some("/outside"), false),
            ("a", Some("b"), true),
        ] {
            item["changes"] =
                json!([{"path":file,"diff":"+sample","kind":{"type":"update","move_path":target}}]);
            assert_eq!(action(FILE, &request, &cwd, &item).is_some(), ok, "{file}");
        }
        assert!(action(FILE, &json!({"itemId":"one","grantRoot":cwd}), &cwd, &item).is_none());
        assert!(action(FILE, &json!({"itemId":"one","changes":[]}), &cwd, &item).is_none());
        let preview = action(FILE, &request, &cwd, &item).unwrap();
        std::os::unix::fs::symlink("/", cwd.join("b")).unwrap();
        assert!(!valid_paths(&cwd, &preview));
    }

    #[tokio::test]
    async fn replacing_an_item_withdraws_the_original_decision() {
        for update in [
            json!({"item":{"type":"commandExecution","id":"a","command":"changed"}}),
            json!({"item":{"type":"commandExecution","id":"a","cwd":"/other"}}),
            json!({"item":{"type":"fileChange","id":"a","changes":[{"path":"other"}]}}),
            json!({"itemId":"a","changes":[{"diff":"+different"}]}),
            json!({"itemId":"a","path":"new-target"}),
            json!({"itemId":"a","command":"different"}),
        ] {
            let (send, recv) = tokio::sync::oneshot::channel();
            let mut pending = Some(Pending {
                id: json!(42),
                item: json!("a"),
                action: json!({}),
                decision: Box::pin(async move { Ok(recv.await?) }),
            });
            assert!(futures_util::poll!(&mut pending.as_mut().unwrap().decision).is_pending());
            assert!(invalidate(&mut pending, "b").is_none());
            let item = item_id("item/updated", &update).unwrap().unwrap();
            assert_eq!(
                invalidate(&mut pending, item),
                Some(decision(&json!(42), false))
            );
            assert!(pending.is_none());
            assert!(send.send(true).is_err());
            assert!(invalidate(&mut pending, item).is_none());
        }
    }

    #[test]
    fn replacement_updates_must_identify_one_item() {
        assert!(item_id("item/started", &json!({"item":{}})).is_err());
        assert!(item_id("item/completed", &json!({"itemId":"a"})).is_err());
        assert!(item_id("item/fileChange/patchUpdated", &json!({"changes":[]})).is_err());
        let ambiguous = json!({"itemId":"a","item":{"id":"b"}});
        assert!(item_id("item/started", &ambiguous).is_err());
        let changed = json!({"itemId":"a","changes":[]});
        assert_eq!(
            item_id("item/fileChange/patchUpdated", &changed).unwrap(),
            Some("a")
        );
    }

    #[test]
    fn sandbox_never_downgrades_read_only_or_extends_access() {
        let cwd = Path::new("/checkout");
        let read = json!({"type":"readOnly","networkAccess":false});
        let edit = json!({"type":"workspaceWrite","networkAccess":false,"writableRoots":[cwd]});
        assert!(matches_sandbox(&read, false, cwd));
        assert!(matches_sandbox(&edit, true, cwd));
        assert!(!matches_sandbox(&edit, false, cwd));
        for mut policy in [read, edit] {
            let write = policy["type"] == "workspaceWrite";
            policy["networkAccess"] = json!(true);
            assert!(!matches_sandbox(&policy, write, cwd));
            policy["networkAccess"] = json!(false);
            policy["writableRoots"] = json!([cwd, "/"]);
            assert!(!matches_sandbox(&policy, write, cwd));
        }
    }

    #[test]
    fn untrusted_input_and_tool_requests_cannot_delegate_permissions() {
        for (method, result) in [
            ("item/tool/requestUserInput", json!({"answers":{}})),
            ("item/tool/call", json!({"success":false,"contentItems":[]})),
            (
                "item/permissions/requestApproval",
                json!({"permissions":{},"scope":"turn"}),
            ),
            (
                "mcpServer/elicitation/request",
                json!({"action":"decline","content":null,"_meta":null}),
            ),
        ] {
            let frame = json!({"id":"x","method":method,"params":{"answers":{"a":"accept"}}});
            assert_eq!(refuse(&frame), json!({"id":"x","result":result}));
        }
    }
}
