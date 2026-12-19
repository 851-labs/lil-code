//! A dedicated Codex App Server v2 stdio connection per turn. Only the native
//! thread ID or a replay marker survives the worker. No provider frame is
//! a public API event.

mod requests;
mod turn;

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::VecDeque, path::Path};

use super::{Event, Peer, Task, native_codex};

const MAX_PENDING: usize = 2 * 1024 * 1024;
// Isolated dynamic tools are deliberately ephemeral. This durable marker
// identifies the replay policy and may never be used as a resume target.
const PROJECT_REPLAY: &str = "codex-project-replay-v1";

fn id(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .context("Invalid Codex ID")
}

// Credentials are scoped to this stdio process. A signed-out account update
// is expected during initialization, but cannot be ignored after login.
fn check_account(frame: &Value, signed_in: bool) -> Result<()> {
    if frame.get("id").is_some() {
        return Ok(());
    }
    let params = &frame["params"];
    match frame["method"].as_str() {
        Some("account/login/completed") => match params["success"].as_bool() {
            Some(true) => {}
            Some(false) => bail!("reauth_required"),
            None => bail!("Malformed Codex login event"),
        },
        Some("account/updated")
            if signed_in && params.get("authMode").is_some_and(Value::is_null) =>
        {
            bail!("reauth_required")
        }
        _ => {}
    }
    Ok(())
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
    let signed_in = matches!(method, "thread/start" | "thread/resume" | "turn/start");
    let mut bytes = 0;
    loop {
        let frame = io.recv().await?;
        if io.provider.native() {
            native_codex::validate_frame(&frame, early.is_some(), io.provider.project())?;
        }
        if frame.get("method").is_none() {
            ensure!(frame["id"] == n, "Unexpected Codex request ID");
            if frame["error"]["code"] == -32000 && method == "account/login/start" {
                bail!("reauth_required");
            }
            // A saved thread can disappear for either login mode. Never
            // replace a rejected resume with a fresh provider session.
            if method == "thread/resume"
                && frame["error"]["code"] == -32602
                && frame.get("result").is_none()
            {
                bail!("resume_unavailable");
            }
            ensure!(
                frame.get("error").is_none() && frame["result"].is_object(),
                "Unexpected or failed Codex response"
            );
            return Ok(frame["result"].clone());
        }
        check_account(&frame, signed_in)?;
        if frame["method"] == "account/login/completed" && frame.get("id").is_none() {
            continue;
        }
        if let Some(queue) = &mut early {
            // A turn's output can precede the acknowledgement containing its
            // real ID. Never surface or approve these frames until matched.
            bytes += serde_json::to_vec(&frame)?.len();
            ensure!(
                bytes <= MAX_PENDING && queue.len() < 512,
                "Codex pre-ack backlog exceeded"
            );
            queue.push_back(frame);
        } else if frame.get("id").is_some() {
            io.send(requests::refuse(&frame)).await?;
        }
    }
}

pub(super) async fn run(io: &mut Peer, task: &Task) -> Result<()> {
    if task.provider.project() {
        ensure!(
            task.session
                .as_deref()
                .is_none_or(|id| id == PROJECT_REPLAY),
            "resume_unavailable"
        );
    }
    let model = initialize(io, task).await?;
    let policy = if task.provider.native() {
        "never"
    } else {
        "on-request"
    };
    let thread = open_thread(io, task, model.as_deref(), policy).await?;
    let session = if task.provider.project() {
        PROJECT_REPLAY.into()
    } else {
        thread.clone()
    };
    io.event(Event::Session(session)).await?;

    let params = turn_params(task, &thread, model.as_deref(), policy);
    let mut early = VecDeque::new();
    let started = rpc(io, 5, "turn/start", params, Some(&mut early)).await?;
    let turn = id(&started["turn"]["id"])?;
    turn::consume(io, task, &thread, turn, early).await
}

async fn initialize(io: &mut Peer, task: &Task) -> Result<Option<String>> {
    rpc(
        io,
        1,
        "initialize",
        json!({
            "clientInfo": {
                "name": "lil_code",
                "title": "Lil Code",
                "version": env!("CARGO_PKG_VERSION")
            },
            "capabilities": {"experimentalApi": true}
        }),
        None,
    )
    .await?;
    io.send(json!({"method":"initialized","params":{}})).await?;

    // Native mode uses only the provider-managed login. The key path
    // checks ephemeral storage before delivering an account key via stdin.
    let config = rpc(io, 2, "config/read", json!({"cwd":task.cwd}), None).await?;

    if task.provider.native() {
        return native_codex::select_model(io, task, &config)
            .await
            .map(Some);
    }
    let config = &config["config"];
    ensure!(
        config["cli_auth_credentials_store"] == "ephemeral"
            && config["openai_base_url"].is_null()
            && config["model_providers"]["openai"].is_null(),
        "Untrusted Codex configuration"
    );
    let super::Provider::CodexKey(key) = &task.provider else {
        bail!("Missing Codex API key");
    };
    ensure!(!key.is_empty(), "Missing Codex API key");
    let login = rpc(
        io,
        3,
        "account/login/start",
        json!({"type":"apiKey","apiKey":key.as_str()}),
        None,
    )
    .await?;
    ensure!(
        login["type"] == "apiKey",
        "Unexpected Codex authentication method"
    );
    Ok(task.model.clone())
}

async fn open_thread(
    io: &mut Peer,
    task: &Task,
    model: Option<&str>,
    policy: &str,
) -> Result<String> {
    let mut options = json!({
        "cwd": task.cwd,
        "model": model,
        "modelProvider": "openai",
        "approvalPolicy": policy,
        "approvalsReviewer": "user",
        "sandbox": if task.edit { "workspace-write" } else { "read-only" },
        "useSearchMcp": false
    });
    let method = if task.provider.project() {
        // openai/codex rust-v0.179.0, app-server/README.md, "Isolated
        // dynamic tools". Older peers may ignore the experimental field.
        options["allowProviderModelFallback"] = json!(false);
        options["environments"] = json!([]);
        options["ephemeral"] = json!(true);
        options["isolatedDynamicTools"] = json!(true);
        options["baseInstructions"] = json!("Help the user work in their selected project.");
        options["developerInstructions"] = json!(crate::project::INSTRUCTIONS);
        let mut tools = crate::project::definitions();
        for tool in &mut tools {
            tool["type"] = json!("function");
        }
        options["dynamicTools"] = json!(tools);
        "thread/start"
    } else if let Some(saved) = &task.session {
        options["threadId"] = json!(saved);
        if task.provider.native() {
            options["excludeTurns"] = json!(true);
        }
        "thread/resume"
    } else {
        options["allowProviderModelFallback"] = json!(false);
        if task.provider.native() {
            options["environments"] = json!([]);
            options["developerInstructions"] =
                json!("Respond in text only. Tools, commands and the project are unavailable.");
        }
        "thread/start"
    };
    let opened = rpc(io, 4, method, options, None).await?;
    let thread = id(&opened["thread"]["id"])?;
    if task.provider.project() {
        ensure!(
            opened["isolatedDynamicTools"] == true,
            "sandbox_unavailable"
        );
    } else {
        ensure!(
            task.session.as_deref().is_none_or(|s| s == thread),
            "Codex resumed a different session"
        );
    }
    ensure!(
        opened["modelProvider"] == "openai"
            && model.is_none_or(|model| opened["model"] == model)
            && opened["cwd"] == json!(task.cwd)
            && matches_sandbox(&opened["sandbox"], task.edit, &task.cwd)
            && opened["approvalPolicy"] == policy
            && opened["approvalsReviewer"] == "user",
        "Codex changed the requested policy"
    );
    if task.provider.native() {
        native_codex::verify_thread(io, thread, task, model.context("model_unavailable")?).await?;
    }
    Ok(thread.to_owned())
}

fn turn_params(task: &Task, thread: &str, model: Option<&str>, policy: &str) -> Value {
    let sandbox = if task.edit {
        json!({
            "type": "workspaceWrite",
            "networkAccess": false,
            "writableRoots": [task.cwd],
            "excludeTmpdirEnvVar": true,
            "excludeSlashTmp": true
        })
    } else {
        json!({"type":"readOnly","networkAccess":false})
    };
    let mut input = vec![json!({"type":"text","text":task.prompt})];
    input.extend(
        task.image_urls
            .iter()
            .map(|url| json!({"type":"image","url":url})),
    );
    let mut params = json!({
        "threadId": thread,
        "input": input,
        "cwd": task.cwd,
        "sandboxPolicy": sandbox,
        "approvalPolicy": policy,
        "approvalsReviewer": "user"
    });
    if task.provider.native() {
        params["environments"] = json!([]);
        params["model"] = json!(model);
    }
    if let Some(level) = task.effort {
        params["effort"] = json!(level);
    }
    params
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
