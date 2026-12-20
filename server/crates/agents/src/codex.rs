//! A dedicated Codex App Server v2 stdio connection per turn. Only the native
//! thread ID or a replay marker survives the worker. No provider frame is
//! a public API event.

mod requests;
mod turn;

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::VecDeque, time::Duration};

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
    let signed_in = matches!(
        method,
        "thread/start" | "thread/resume" | "thread/settings/update" | "thread/read" | "turn/start"
    );
    // Codex acknowledges the key before refreshing session policy. Wait
    // for the matching completion too, or the refresh may revoke a newly
    // created isolated thread (account_processor.rs, rust-v0.179.0).
    let mut awaiting_login = method == "account/login/start";
    let mut acknowledged = None;
    let mut bytes = 0;
    loop {
        let frame = io.recv().await?;
        native_codex::validate_frame(&frame, &io.provider, early.is_some().then_some(io.access))?;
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
            if !awaiting_login {
                return Ok(frame["result"].clone());
            }
            ensure!(acknowledged.is_none(), "Duplicate Codex login response");
            ensure!(
                frame["result"]["type"] == "apiKey",
                "Unexpected Codex login type"
            );
            acknowledged = Some(frame["result"].clone());
            continue;
        }
        check_account(&frame, signed_in || acknowledged.is_some())?;
        if frame["method"] == "account/login/completed" && frame.get("id").is_none() {
            ensure!(
                awaiting_login
                    && frame["params"]["loginId"].is_null()
                    && frame["params"]["error"].is_null(),
                "Unexpected Codex login completion"
            );
            awaiting_login = false;
            if let Some(result) = acknowledged {
                return Ok(result);
            }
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
    ensure!(
        task.session
            .as_deref()
            .is_none_or(|id| (id == PROJECT_REPLAY) == task.project()),
        "resume_unavailable"
    );
    let model = initialize(io, task).await?;
    let thread = open_thread(io, task, model.as_deref()).await?;
    let session = if task.project() {
        PROJECT_REPLAY.into()
    } else {
        thread.clone()
    };
    io.event(Event::Session(session)).await?;

    let params = turn_params(task, &thread, model.as_deref());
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
    ensure!(
        native_codex::key_configuration_valid(&config),
        "Untrusted Codex configuration"
    );
    let super::Provider::CodexKey(key) = &task.provider else {
        bail!("Missing Codex API key");
    };
    ensure!(!key.is_empty(), "Missing Codex API key");
    let login = tokio::time::timeout(
        Duration::from_secs(15),
        rpc(
            io,
            3,
            "account/login/start",
            json!({"type":"apiKey","apiKey":key.as_str()}),
            None,
        ),
    )
    .await
    .context("timeout")??;
    ensure!(
        login["type"] == "apiKey",
        "Unexpected Codex authentication method"
    );
    Ok(task.model.clone())
}

async fn open_thread(io: &mut Peer, task: &Task, model: Option<&str>) -> Result<String> {
    let mut options = json!({
        "cwd": task.cwd,
        "model": model,
        "modelProvider": "openai",
        "approvalPolicy": "never",
        "approvalsReviewer": "user",
        "sandbox": "read-only",
        "useSearchMcp": false
    });
    let method = if task.project() {
        // openai/codex rust-v0.179.0, app-server/README.md, "Isolated
        // dynamic tools". Older peers may ignore the experimental field.
        options["allowProviderModelFallback"] = json!(false);
        options["environments"] = json!([]);
        options["ephemeral"] = json!(true);
        options["isolatedDynamicTools"] = json!(true);
        options["baseInstructions"] = json!("Help the user work in their selected project.");
        options["developerInstructions"] = json!(crate::project::instructions(task.access));
        let mut tools = crate::project::definitions(task.access);
        for tool in &mut tools {
            tool["type"] = json!("function");
        }
        options["dynamicTools"] = json!(tools);
        "thread/start"
    } else if let Some(saved) = &task.session {
        options["threadId"] = json!(saved);
        options["excludeTurns"] = json!(true);
        "thread/resume"
    } else {
        options["allowProviderModelFallback"] = json!(false);
        options["environments"] = json!([]);
        options["developerInstructions"] = json!(crate::project::instructions(task.access));
        "thread/start"
    };
    let opened = rpc(io, 4, method, options, None).await?;
    let thread = id(&opened["thread"]["id"])?;
    if task.project() {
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
            && matches_sandbox(&opened["sandbox"])
            && opened["approvalPolicy"] == "never"
            && opened["approvalsReviewer"] == "user",
        "Codex changed the requested policy"
    );
    let selected = opened["model"]
        .as_str()
        .filter(|v| !v.is_empty())
        .context("model_unavailable")?;
    native_codex::verify_thread(io, thread, task, selected).await?;
    Ok(thread.to_owned())
}

fn turn_params(task: &Task, thread: &str, model: Option<&str>) -> Value {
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
        "sandboxPolicy": {"type":"readOnly","networkAccess":false},
        "environments": [],
        "approvalPolicy": "never",
        "approvalsReviewer": "user"
    });
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    if let Some(level) = task.effort {
        params["effort"] = json!(level);
    }
    params
}

fn matches_sandbox(sandbox: &Value) -> bool {
    sandbox["type"] == "readOnly"
        && sandbox["networkAccess"] == false
        && sandbox
            .get("writableRoots")
            .is_none_or(|roots| roots.as_array().is_some_and(Vec::is_empty))
}
