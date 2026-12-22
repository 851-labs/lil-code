//! Codex App Server v2 over stdio. A worker keeps its restricted login while
//! each conversation owns its native thread. Project tools use a fresh,
//! isolated ephemeral thread for every turn.

mod requests;
pub(crate) mod router;
mod rpc;
pub(crate) mod session;
mod turn;

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::{Event, Peer, Task, native_codex};
use rpc::check_account;
pub(super) use rpc::{ResumeUnavailable, Rpc};
pub(crate) use session::Session;

const MAX_PENDING: usize = 2 * 1024 * 1024;
// Isolated dynamic tools are deliberately ephemeral. This durable marker
// identifies the replay policy and may never be used as a resume target.
const PROJECT_REPLAY: &str = "codex-project-replay-v1";

fn id(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .context("Invalid Codex ID")
}

pub(super) async fn run(io: &mut Peer, task: &Task) -> Result<()> {
    Session::default().turn(io, task).await
}

#[derive(Clone)]
struct Thread {
    id: String,
    model: String,
}

async fn open_thread(io: &mut Peer, task: &Task, model: Option<&str>, rpc: Rpc) -> Result<Thread> {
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
    let opened = rpc.call(io, 4, method, options, None).await?;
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
    ensure!(
        thread != PROJECT_REPLAY
            && !task.provider.contains_credential(thread)
            && !task.provider.contains_credential(selected),
        "Invalid Codex thread identity"
    );
    Ok(Thread {
        id: thread.to_owned(),
        model: selected.to_owned(),
    })
}

fn turn_params(task: &Task, thread: &str, model: &str) -> Value {
    let mut input = vec![json!({"type":"text","text":task.prompt})];
    input.extend(
        task.image_urls
            .iter()
            .map(|url| json!({"type":"image","url":url})),
    );
    let mut params = json!({
        "threadId": thread,
        "model": model,
        "input": input,
        "cwd": task.cwd,
        "sandboxPolicy": {"type":"readOnly","networkAccess":false},
        "environments": [],
        "approvalPolicy": "never",
        "approvalsReviewer": "user"
    });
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
