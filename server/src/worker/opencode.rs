//! One ACP v1 connection per turn. OpenCode keeps the native conversation.
//! Only messages between sending session/prompt and receiving its reply are live.

use std::path::{Component, Path};

use anyhow::{Context, Result, bail, ensure};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::{Event, Interrupted, Peer, Task};
use crate::interaction::Tools;
use lil_code_protocol::{PlanStatus, PlanStep, ToolKind, ToolOutcome, ToolProgress};

/// OpenCode v2 applies ordered permissions. Turn off checkout-supplied
/// configuration and limit tools to reading the project and once-only edits.
/// These provider settings supplement the OS sandbox.
pub(super) fn configure(command: &mut tokio::process::Command, task: &Task) {
    let mut rules = Vec::new();
    for (action, effect) in [
        ("*", "deny"),
        ("read", "allow"),
        ("glob", "allow"),
        ("grep", "allow"),
        ("external_directory", "deny"),
        ("shell", if task.edit { "ask" } else { "deny" }),
        ("edit", if task.edit { "ask" } else { "deny" }),
    ] {
        rules.push(json!({"action":action,"resource":"*","effect":effect}));
    }
    command
        .env("OPENAI_API_KEY", task.credential.as_str())
        .env("OPENCODE_DISABLE_PROJECT_CONFIG", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "1")
        .env(
            "OPENCODE_CONFIG_CONTENT",
            json!({
                // Lil Code already keeps the thread summary. A separate OpenCode
                // title request could send the prompt to another, unselected model.
                "agents":{"title":{"disabled":true}},
                "automations":false,"snapshots":false,"permissions":rules
            })
            .to_string(),
        );
}

pub(super) async fn run(io: &mut Peer, task: &Task) -> Result<()> {
    let init = rpc(
        io,
        1,
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientInfo": {"name":"lil-code","version":env!("CARGO_PKG_VERSION")},
            "clientCapabilities": {}
        }),
        None,
    )
    .await?;
    ensure!(init["protocolVersion"] == 1, "unsupported_acp_version");

    let mut setup = json!({"cwd":task.cwd, "mcpServers":[]});
    let method = match task.session.as_deref() {
        Some(session) => {
            setup["sessionId"] = json!(session);
            resume_method(&init["agentCapabilities"])?
        }
        None => "session/new",
    };
    let state = rpc(io, 2, method, setup, None).await?;
    let session = match task.session.as_deref() {
        Some(saved) => {
            ensure!(
                state.get("sessionId").is_none_or(|id| id == saved),
                "resume_mismatch"
            );
            saved
        }
        None => state["sessionId"].as_str().context("missing_session")?,
    };
    ensure!(
        !session.is_empty() && session.len() <= 512,
        "invalid_session"
    );
    io.event(Event::Session(session.to_owned())).await?;

    // The supervisor supplies only an OpenAI key. Reject implicit selections
    // from any unrelated provider before accepting the user's prompt.
    let selection = model_option(&state)?;
    let model = task
        .model
        .as_deref()
        .or_else(|| selection["currentValue"].as_str())
        .context("model_unavailable")?;
    ensure!(
        model
            .strip_prefix("openai/")
            .is_some_and(|id| !id.trim().is_empty()),
        "model_unavailable"
    );
    if selection["currentValue"] != model {
        ensure!(
            has_choice(&selection["options"], model),
            "model_unavailable"
        );
        let config_id = selection["id"].as_str().context("missing_model_setting")?;
        let changed = rpc(
            io,
            3,
            "session/set_config_option",
            json!({
                "sessionId":session,"configId":config_id,"value":model
            }),
            None,
        )
        .await?;
        ensure!(
            model_option(&changed)?["currentValue"] == model,
            "model_unavailable"
        );
    }

    let result = rpc(
        io,
        4,
        "session/prompt",
        json!({
            "sessionId":session,"prompt":[{"type":"text","text":task.prompt}]
        }),
        Some((session, task)),
    )
    .await?;
    match result["stopReason"].as_str() {
        Some("end_turn") => Ok(()),
        Some("cancelled") => Err(Interrupted.into()),
        _ => bail!("incomplete_prompt"),
    }
}

fn resume_method(capabilities: &Value) -> Result<&'static str> {
    if capabilities["sessionCapabilities"]["resume"].is_object() {
        Ok("session/resume")
    } else if capabilities["loadSession"] == true {
        Ok("session/load")
    } else {
        bail!("resume_unavailable")
    }
}

fn model_option(state: &Value) -> Result<&Value> {
    state["configOptions"]
        .as_array()
        .and_then(|options| {
            options
                .iter()
                .find(|o| o["type"] == "select" && (o["category"] == "model" || o["id"] == "model"))
        })
        .context("model_unavailable")
}

fn has_choice(options: &Value, model: &str) -> bool {
    options.as_array().is_some_and(|choices| {
        choices
            .iter()
            .any(|choice| choice["value"] == model || has_choice(&choice["options"], model))
    })
}

// OpenCode translates option IDs directly to its own decisions. Check both
// the advertised kind and its ID. Never infer authority from a display name.
fn action(request: &Value, cwd: &Path) -> Option<Value> {
    const MAX_ACTION: usize = 64 * 1024;
    if request.to_string().len() > MAX_ACTION {
        return None;
    }
    let mut allow = false;
    let mut reject = false;
    let mut always = false;
    for option in request["options"].as_array()? {
        match (option["kind"].as_str()?, option["optionId"].as_str()?) {
            ("allow_once", "once") if !allow => allow = true,
            ("reject_once", "reject") if !reject => reject = true,
            ("allow_always", "always") if !always => always = true,
            _ => return None,
        }
    }
    let tool = &request["toolCall"];
    let input = &tool["rawInput"];
    if tool["status"] != "pending" || !tool["_meta"]["opencode/child-session"].is_null() {
        return None;
    }
    if !allow
        || !reject
        || tool["toolCallId"].as_str()?.trim().is_empty()
        || tool["title"].as_str()?.trim().is_empty()
        || input.as_object()?.is_empty()
    {
        return None;
    }
    let locations = tool["locations"].as_array()?;
    let [location] = locations.as_slice() else {
        return None;
    };
    let target = Path::new(location["path"].as_str()?);
    if !within_project(target, cwd) {
        return None;
    }
    let name = tool["name"].as_str()?;
    let mut action = match (tool["kind"].as_str()?, name) {
        ("execute", "shell" | "bash") => {
            let command = input["command"].as_str().filter(|s| !s.trim().is_empty())?;
            let dir = match (input.get("workdir"), input.get("cwd")) {
                (Some(dir), None) | (None, Some(dir)) => dir.as_str()?,
                _ => return None,
            };
            let path = cwd.join(dir);
            if path.as_os_str() != target.as_os_str()
                || !path.is_dir()
                || input.get("cmd").is_some()
            {
                return None;
            }
            json!({"kind":"command","command":command,"cwd":path})
        }
        // Do not infer patch paths or hunks from a preview. We cannot replay
        // OpenCode's fuzzy patch parser, so patch and apply_patch are denied.
        ("edit", "edit" | "write") => {
            let changes = tool["content"].as_array()?;
            let [diff] = changes.as_slice() else {
                return None;
            };
            let file = match (input.get("path"), input.get("filePath")) {
                (Some(path), None) | (None, Some(path)) => path.as_str()?,
                _ => return None,
            };
            if cwd.join(file).as_os_str() != target.as_os_str()
                || target.is_dir()
                || diff["type"] != "diff"
                || diff["path"] != location["path"]
                || !matches!(diff.get("oldText"), Some(Value::Null | Value::String(_)))
                || !matches_preview(name, input, diff)
            {
                return None;
            }
            json!({"kind":"fileChange","changes":changes,"cwd":cwd})
        }
        _ => return None,
    };
    action["scope"] = json!("once");
    action["toolCallId"] = tool["toolCallId"].clone();
    action["title"] = tool["title"].clone();
    action["rawInput"] = input.clone();
    (action.to_string().len() <= MAX_ACTION).then_some(action)
}

// Only authorize a write or one exact, unambiguous literal replacement. Do
// not accept hidden alternate targets, extra edits, or fuzzy matching.
fn matches_preview(name: &str, input: &Value, diff: &Value) -> bool {
    let (Some(fields), Some(after)) = (input.as_object(), diff["newText"].as_str()) else {
        return false;
    };
    // The caller has already validated exactly one path field.
    if name == "write" {
        return fields.len() == 2 && input["content"] == after;
    }
    let (Some(before), Some(old), Some(new)) = (
        diff["oldText"].as_str(),
        input["oldString"].as_str(),
        input["newString"].as_str(),
    ) else {
        return false;
    };
    let expected_fields = match input.get("replaceAll") {
        None => 3,
        Some(Value::Bool(false)) => 4,
        _ => return false,
    };
    fields.len() == expected_fields
        && !old.is_empty()
        && old != new
        && before.contains(old)
        && before.find(old) == before.rfind(old)
        && before.replacen(old, new, 1) == after
}

// Refuse ambiguous targets and symlinks. This filters misleading prompts.
// The worker's OS sandbox must independently constrain actual file access.
fn within_project(path: &Path, cwd: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(cwd) else {
        return false;
    };
    let mut check = cwd.to_owned();
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return false;
        };
        check.push(name);
        match check.symlink_metadata() {
            Ok(m) if !m.is_file() && !m.is_dir() => return false,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return false,
            _ => {}
        }
    }
    true
}

fn decision(id: &Value, answer: Option<bool>) -> Value {
    let outcome = match answer {
        Some(allow) => json!({"outcome":"selected","optionId":if allow {"once"} else {"reject"}}),
        None => json!({"outcome":"cancelled"}),
    };
    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}})
}

fn event(update: &Value) -> Result<Option<Event>> {
    let content = &update["content"];
    match update["sessionUpdate"].as_str() {
        Some("agent_message_chunk") if content["type"] == "text" => Ok(Some(Event::Text(
            content["text"]
                .as_str()
                .context("invalid_agent_text")?
                .to_owned(),
        ))),
        Some("tool_call" | "tool_call_update") => {
            // Never interleave raw titles or IDs between text fragments.
            // The credential filter must see uninterrupted output.
            let mut text = String::new();
            for part in content.as_array().into_iter().flatten() {
                if part["type"] == "content"
                    && part["content"]["type"] == "text"
                    && let Some(body) = part["content"]["text"].as_str()
                {
                    text.push_str(body);
                }
            }
            Ok((!text.is_empty()).then_some(Event::Tool(text)))
        }
        // Thoughts, replay metadata and unadvertised content never become agent text.
        _ => Ok(None),
    }
}

fn activity(io: &mut Peer, tools: &mut Tools, update: &Value) -> Result<()> {
    let kind = update["sessionUpdate"].as_str();
    if kind == Some("plan") {
        let mut steps = Vec::new();
        for entry in update["entries"].as_array().context("invalid_plan")? {
            let status = match entry["status"].as_str() {
                Some("pending") => PlanStatus::Pending,
                Some("in_progress") => PlanStatus::InProgress,
                Some("completed") => PlanStatus::Completed,
                _ => bail!("invalid_plan_step"),
            };
            steps.push(PlanStep {
                step: entry["content"]
                    .as_str()
                    .context("invalid_plan_step")?
                    .to_owned(),
                status,
            });
        }
        return io.plan(None, steps);
    }
    if !matches!(kind, Some("tool_call" | "tool_call_update")) {
        return Ok(());
    }
    let id = update["toolCallId"].as_str().context("invalid_tool_call")?;
    let sink = &io.output.sink;
    if kind == Some("tool_call") {
        let tool = match update["kind"].as_str() {
            Some("execute") => ToolKind::Command,
            Some("read") => ToolKind::Read,
            Some("edit" | "delete" | "move") => ToolKind::FileChange,
            Some("search" | "fetch") => ToolKind::Search,
            _ => ToolKind::Other,
        };
        tools.start(sink, id, tool)?;
    }
    if update["content"].is_array() {
        tools.update(sink, id, ToolProgress::Output)?;
    } else if update["status"] == "in_progress" {
        tools.update(sink, id, ToolProgress::Working)?;
    }
    match update["status"].as_str() {
        Some("completed") => tools.end(sink, id, ToolOutcome::Completed),
        Some("failed") => tools.end(sink, id, ToolOutcome::Failed),
        _ => Ok(()),
    }
}

struct Pending {
    id: Value,
    tool_id: String,
    answer: BoxFuture<'static, Result<bool>>,
}

// ACP tool updates are partial. Any update to this call can supersede the
// reviewed action. Drop the approval future before replying to the peer.
fn invalidate_tool(pending: &mut Option<Pending>, update: &Value) -> Option<Value> {
    if update["toolCallId"] == pending.as_ref()?.tool_id {
        let id = pending.take()?.id;
        return Some(decision(&id, None));
    }
    None
}

// Process peer requests while awaiting our own reply. In particular, keep
// reading during a human decision so a withdrawal can invalidate the prompt.
async fn rpc(
    io: &mut Peer,
    id: u32,
    method: &str,
    params: Value,
    live: Option<(&str, &Task)>,
) -> Result<Value> {
    io.send(json!({"jsonrpc":"2.0","method":method,"id":id,"params":params}))
        .await?;
    let mut pending: Option<Pending> = None;
    let mut tools = Tools::default();
    loop {
        let msg = match &mut pending {
            None => io.recv().await?,
            Some(ask) => tokio::select! {
                biased;
                incoming = io.recv() => incoming?,
                answer = &mut ask.answer => {
                    io.send(decision(&ask.id, Some(answer?))).await?;
                    pending = None;
                    continue;
                }
            },
        };
        ensure!(msg["jsonrpc"] == "2.0", "invalid_acp_envelope");
        let Some(name) = msg.get("method") else {
            ensure!(
                msg["id"] == id && msg.get("result").is_some() != msg.get("error").is_some(),
                "unexpected_acp_response"
            );
            if let Some(pending_id) = pending.take().map(|ask| ask.id) {
                io.send(decision(&pending_id, None)).await?;
            }
            if let Some(error) = msg.get("error") {
                match error["code"].as_i64() {
                    Some(-32000) => bail!("reauth_required"),
                    Some(-32800) => return Err(Interrupted.into()),
                    _ if matches!(method, "session/resume" | "session/load") => {
                        bail!("resume_unavailable")
                    }
                    _ => bail!("acp_request_failed"),
                }
            }
            ensure!(msg["result"].is_object(), "invalid_acp_result");
            return Ok(msg["result"].clone());
        };
        ensure!(
            name.is_string() && msg.get("result").is_none() && msg.get("error").is_none(),
            "invalid_acp_method"
        );
        let params = &msg["params"];
        let active = live.filter(|(session, _)| params["sessionId"] == *session);
        if let Some(key) = msg.get("id") {
            ensure!(key.is_string() || key.is_i64(), "invalid_acp_request_id");
            ensure!(
                pending.as_ref().is_none_or(|p| p.id != *key),
                "duplicate_acp_request_id"
            );
            if name != "session/request_permission" {
                io.send(json!({"jsonrpc":"2.0","id":key,"error":{"code":-32601,"message":"Method not found"}})).await?;
            } else if let Some((_, task)) = active
                && task.edit
                && pending.is_none()
                && let Some(action) = action(params, &task.cwd)
            {
                pending = Some(Pending {
                    id: key.clone(),
                    tool_id: action["toolCallId"]
                        .as_str()
                        .context("invalid_tool_call")?
                        .to_owned(),
                    answer: Box::pin(io.approve(action)),
                });
            } else {
                // A second request for this call invalidates the first even
                // if its JSON-RPC request ID or available choices changed.
                if active.is_some()
                    && let Some(rejection) = invalidate_tool(&mut pending, &params["toolCall"])
                {
                    io.send(rejection).await?;
                }
                io.send(decision(key, None)).await?;
            }
        } else if name == "$/cancel_request"
            && pending
                .as_ref()
                .is_some_and(|p| p.id == params["requestId"])
        {
            pending = None;
            io.send(decision(&params["requestId"], None)).await?;
        } else if active.is_some() && name == "session/update" {
            let update = &params["update"];
            if let Some(rejection) = invalidate_tool(&mut pending, update) {
                io.send(rejection).await?;
            }
            activity(io, &mut tools, update)?;
            if let Some(event) = event(update)? {
                io.event(event).await?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_advertised_sessions_resume() {
        let mut caps = json!({"sessionCapabilities":{"resume":{}},"loadSession":true});
        assert_eq!(resume_method(&caps).unwrap(), "session/resume");
        caps["sessionCapabilities"]["resume"] = json!("yes");
        assert_eq!(resume_method(&caps).unwrap(), "session/load");
        caps["loadSession"] = json!(false);
        assert!(resume_method(&caps).is_err());
    }

    #[test]
    fn selects_by_config_id_including_grouped_models() {
        let state = json!({"configOptions":[
            {"type":"select","category":"mode","id":"mode"},
            {"type":"select","category":"model","id":"engine","options":[
                {"group":"OpenAI","options":[{"value":"openai/small"}]},
                {"value":"openai/large"}
            ]}
        ]});
        let option = model_option(&state).unwrap();
        assert_eq!(option["id"], "engine");
        assert!(has_choice(&option["options"], "openai/small"));
        assert!(has_choice(&option["options"], "openai/large"));
        assert!(!has_choice(&option["options"], "small"));
    }

    #[test]
    fn one_concrete_command_with_unambiguous_once_and_reject_ids() {
        let cwd = std::env::current_dir().unwrap();
        let request = json!({
            "toolCall":{"name":"shell","title":"Build","kind":"execute","toolCallId":"build-1","status":"pending",
                "locations":[{"path":cwd}], "rawInput":{"command":"make test","cwd":cwd}},
            "options":[
                {"kind":"allow_once","optionId":"once"},
                {"kind":"reject_once","optionId":"reject"},
                {"kind":"allow_always","optionId":"always"}
            ]
        });
        assert_eq!(
            action(&request, &cwd).unwrap()["rawInput"]["command"],
            "make test"
        );
        for (path, value) in [
            ("/toolCall/rawInput", json!({})),
            ("/toolCall/status", json!("completed")),
            ("/toolCall/locations/0/path", json!(cwd.join("../other"))),
            ("/toolCall/rawInput/command", json!(" ")),
            ("/toolCall/rawInput/cwd", json!("/")),
            ("/toolCall/name", json!("untrusted")),
            ("/toolCall/kind", json!("other")),
            ("/toolCall/toolCallId", json!("")),
            ("/options/0/optionId", json!("always")),
            ("/options/1/optionId", json!("once")),
            ("/options/2", json!({"kind":"allow_once","optionId":"once"})),
            (
                "/options",
                json!([{"kind":"allow_always","optionId":"always"}]),
            ),
        ] {
            let mut bad = request.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(action(&bad, &cwd).is_none(), "{path}");
        }
        let id = json!(0);
        assert_eq!(
            decision(&id, Some(true))["result"]["outcome"]["optionId"],
            "once"
        );
        assert_eq!(
            decision(&id, Some(false))["result"]["outcome"]["optionId"],
            "reject"
        );
        assert_eq!(
            decision(&id, None)["result"]["outcome"],
            json!({"outcome":"cancelled"})
        );
    }

    #[test]
    fn approvals_require_complete_matching_file_diffs() {
        let cwd = std::env::current_dir().unwrap();
        let path = cwd.join("sample.md");
        let mut request = json!({
            "toolCall":{"title":"sample.md","name":"write","kind":"edit","toolCallId":"file-1","status":"pending",
                "locations":[{"path":path}], "rawInput":{"path":"sample.md","content":"Hello"},
                "content":[{"path":path,"type":"diff","oldText":null,"newText":"Hello"}]},
            "options":[
                {"kind":"allow_once","optionId":"once"},
                {"kind":"reject_once","optionId":"reject"}
            ]
        });
        let approval = action(&request, &cwd).unwrap();
        assert_eq!(approval["kind"], "fileChange");
        assert_eq!(approval["changes"], request["toolCall"]["content"]);
        for (path, value) in [
            ("/toolCall/rawInput/path", json!("elsewhere")),
            ("/toolCall/rawInput/content", json!("different")),
            ("/toolCall/content/0/oldText", json!(false)),
            ("/toolCall/content/0/path", json!("/outside")),
            ("/toolCall/content", json!([])),
            ("/toolCall/title", json!("x".repeat(65536))),
        ] {
            let mut bad = request.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(action(&bad, &cwd).is_none(), "{path}");
        }
        request["toolCall"]["_meta"] = json!({"opencode/child-session":{"id":"child"}});
        assert!(action(&request, &cwd).is_none());
    }

    #[test]
    fn edit_must_reproduce_the_entire_preview_at_one_explicit_path() {
        let cwd = std::env::current_dir().unwrap();
        let path = cwd.join("sample.md");
        let request = json!({
            "toolCall":{"title":"sample.md","name":"edit","kind":"edit","toolCallId":"edit-1","status":"pending",
                "locations":[{"path":path}],
                "rawInput":{"path":"sample.md","oldString":"one","newString":"two"},
                "content":[{"path":path,"type":"diff","oldText":"one line","newText":"two line"}]},
            "options":[
                {"kind":"allow_once","optionId":"once"},
                {"kind":"reject_once","optionId":"reject"}
            ]
        });
        assert!(action(&request, &cwd).is_some());
        for (field, value) in [
            ("/toolCall/rawInput/path", json!("another.md")),
            ("/toolCall/rawInput/oldString", json!("missing")),
            ("/toolCall/rawInput/newString", json!("unreviewed")),
            ("/toolCall/content/0/newText", json!("two lines")),
            ("/toolCall/content/0/oldText", Value::Null),
            ("/toolCall/locations/0/path", json!(cwd.join("other.md"))),
        ] {
            let mut bad = request.clone();
            *bad.pointer_mut(field).unwrap() = value;
            assert!(action(&bad, &cwd).is_none(), "{field}");
        }
        let mut ambiguous = request.clone();
        ambiguous["toolCall"]["content"][0]["oldText"] = json!("one one");
        ambiguous["toolCall"]["content"][0]["newText"] = json!("two one");
        assert!(action(&ambiguous, &cwd).is_none());
        for key in ["filePath", "patchText", "replaceAll", "other"] {
            let mut bad = request.clone();
            bad["toolCall"]["rawInput"][key] = json!(true);
            assert!(action(&bad, &cwd).is_none(), "{key}");
        }
        for name in ["patch", "apply_patch"] {
            let mut bad = request.clone();
            bad["toolCall"]["name"] = json!(name);
            bad["toolCall"]["rawInput"] = json!({
                "patchText":"*** Begin Patch\n*** Delete File: other.md\n*** End Patch"
            });
            assert!(action(&bad, &cwd).is_none(), "{name}");
        }
    }

    #[tokio::test]
    async fn changed_or_finished_tool_invalidates_a_delayed_allow() {
        for update in [
            json!({"sessionUpdate":"tool_call_update","toolCallId":"build","status":"completed"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"build","status":"failed"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"build","rawInput":{"command":"changed"}}),
            json!({"sessionUpdate":"tool_call","toolCallId":"build","status":"pending"}),
            json!({"toolCallId":"build","rawInput":{"command":"updated permission request"}}),
        ] {
            let (allow, receive) = tokio::sync::oneshot::channel();
            let mut pending = Some(Pending {
                id: json!(0),
                tool_id: "build".into(),
                answer: Box::pin(async move { Ok(receive.await?) }),
            });
            assert!(futures_util::poll!(&mut pending.as_mut().unwrap().answer).is_pending());
            let unrelated = json!({"sessionUpdate":"tool_call_update","toolCallId":"other","status":"completed"});
            assert!(invalidate_tool(&mut pending, &unrelated).is_none());
            assert_eq!(
                invalidate_tool(&mut pending, &update),
                Some(decision(&json!(0), None))
            );
            assert!(pending.is_none());
            assert!(allow.send(true).is_err());
            assert!(invalidate_tool(&mut pending, &update).is_none());
        }
    }

    #[test]
    fn separate_agent_text_from_thoughts_and_tool_output() {
        let mut chunk =
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi"}});
        assert!(matches!(event(&chunk).unwrap(),Some(Event::Text(t)) if t == "hi"));
        chunk["sessionUpdate"] = json!("agent_thought_chunk");
        assert!(event(&chunk).unwrap().is_none());
        let tool = json!({"sessionUpdate":"tool_call_update","toolCallId":"run","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":"result"}}],
            "rawOutput":{"metadata":{"other":"unrelated"}}});
        assert!(
            matches!(event(&tool).unwrap(),Some(Event::Tool(t)) if t.ends_with("result") && !t.contains("unrelated"))
        );
    }
}
