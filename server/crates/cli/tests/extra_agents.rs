//! Public ACP account and admission checks. No installed provider, provider
//! network or real login is used. A private script exercises the OS sandbox.
#[path = "support/json.rs"]
mod json_api;
mod support;

use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};
use support::Server;
use tokio::time::{sleep, timeout};

const AGENTS: [(&str, &str, &str); 2] = [
    ("gemini", "gemini-2.5-flash", "0.74.0"),
    ("antigravity", "gemini-3.1-pro", "1.5.32"),
];
const LIMIT: Duration = Duration::from_secs(15);

async fn boot(root: &Path, enabled: bool) -> Server {
    let mut command = Server::command(&root.join("profile"));
    command
        .env("HOME", root)
        .env("LIL_CODE_TOKEN", "synthetic-owner")
        .env("GEMINI_API_KEY", "synthetic-host")
        .env("GOOGLE_API_KEY", "synthetic-host")
        .env("OPENAI_API_KEY", "synthetic-host");
    if enabled {
        for (agent, _, _) in AGENTS {
            let exe = root.join(format!("{agent}.mjs"));
            fs::write(&exe, PEER).unwrap();
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
            command.arg(format!("--{agent}")).arg(exe);
        }
    }
    Server::spawn(command, "synthetic extra agents profile", LIMIT).await
}

fn account(agent: &str) -> Value {
    json!({
        "requestId":format!("save-{agent}"),"name":agent,"agent":agent,"auth":"apiKey",
        "credential":format!("fixture-only-{agent}")
    })
}

#[tokio::test]
async fn neither_adapter_is_enabled_by_an_environment_key_or_account_alone() {
    let root = tempfile::tempdir().unwrap();
    let mut server = boot(root.path(), false).await;
    let list = server.ok("agent.list", json!({})).await;
    for (agent, model, _) in AGENTS {
        assert!(
            !list["agents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["agent"] == agent)
        );
        let mut input = account(agent);
        input.as_object_mut().unwrap().remove("auth");
        server.reject("account.save", input, "invalid_params").await;
        let subscription = json!({
            "requestId":format!("subscription-{agent}"),"agent":agent,
            "name":agent,"auth":"subscription"
        });
        server
            .reject("account.save", subscription, "invalid_params")
            .await;
        let saved = server.ok("account.save", account(agent)).await;
        assert_eq!(saved["provider"], "google");
        assert_eq!(saved["credentialStatus"], "apiKey");
        assert!(!saved.to_string().contains("fixture-only"));
        let id = &saved["accountId"];
        let status = server
            .ok("agent.inspect", json!({"agent":agent,"accountId":id}))
            .await;
        assert_eq!(status["status"], "notConfigured");
        server
            .reject(
                "account.bind",
                json!({"requestId":agent,"accountId":id,"connected":true}),
                "invalid_params",
            )
            .await;
        let start = json!({"requestId":agent,"accountId":id,"model":model,"prompt":"hello"});
        server
            .reject("thread.start", start, "agent_unavailable")
            .await;
    }
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn metered_acp_admission_requires_an_explicit_folderless_conversation() {
    let root = tempfile::tempdir().unwrap();
    let mut server = boot(root.path(), true).await;
    let project = root.path().join("project");
    fs::create_dir(&project).unwrap();
    let registered = server
        .ok(
            "project.register",
            json!({"requestId":"project","path":project,"trusted":true}),
        )
        .await;
    let project = &registered["projectId"];
    server
        .ok(
            "task.configure",
            json!({"requestId":"enable","enabled":true}),
        )
        .await;
    for (agent, model, _) in AGENTS {
        let saved = server.ok("account.save", account(agent)).await;
        let id = &saved["accountId"];
        let mut start = json!({"requestId":agent,"accountId":id,"prompt":"hello"});
        server
            .reject("thread.start", start.clone(), "invalid_params")
            .await;
        start["model"] = json!(model);
        for bad in [
            json!({"model":"auto"}),
            json!({"model":"openai/other"}),
            json!({"model":"gemini-model/other"}),
            json!({"model":format!("gemini-{}", "a".repeat(122))}),
            json!({"prompt":account(agent)["credential"]}),
            json!({"effort":"high"}),
            json!({"projectId":project}),
            json!({"projectId":project,"access":"read"}),
            json!({"projectId":project,"access":"edit"}),
            json!({"access":"edit"}),
            json!({"attachmentIds":["private"]}),
        ] {
            let mut attempt = start.clone();
            attempt
                .as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            server
                .reject("thread.start", attempt, "invalid_params")
                .await;
        }
        let task = json!({
            "requestId":format!("task-{agent}"),"agent":agent,"model":model,
            "projectId":project,"accountId":id,"prompt":"event",
            "trigger":{"kind":"event","eventType":"example"}
        });
        server.reject("task.create", task, "invalid_params").await;
        for (key, value) in [
            ("defaultAccountId", id.clone()),
            ("defaultModel", json!(model)),
        ] {
            server
                .ok(
                    "preferences.set",
                    json!({"requestId":format!("{key}-{agent}"),"key":key,"value":value}),
                )
                .await;
        }
        server
            .reject(
                "thread.start",
                json!({"requestId":"implicit","prompt":"hello"}),
                "invalid_params",
            )
            .await;
        let clear = json!({
            "requestId":format!("clear-{agent}"),"name":agent,"agent":agent,
            "accountId":id,"clearCredential":true
        });
        server.ok("account.save", clear).await;
        server
            .reject("thread.start", start, "reauth_required")
            .await;
    }
    assert_eq!(
        server.ok("thread.list", json!({})).await["threads"],
        json!([])
    );
    server.child.kill().await.unwrap();
}

async fn completed(server: &Server, receipt: &Value, expected: &str) {
    timeout(LIMIT, async {
        loop {
            let view = server
                .ok(
                    "thread.read",
                    json!({"threadId":receipt["threadId"],"limit":1}),
                )
                .await;
            assert!(!view.to_string().contains("fixture-only"));
            assert_eq!(view["thread"]["access"], "none");
            assert!(view["thread"]["projectId"].is_null());
            assert_eq!(view["thread"]["turnId"], receipt["turnId"]);
            assert_eq!(view["pending"], json!([]));
            if view["thread"]["status"] != "running" {
                assert_eq!(
                    view["thread"]["status"], "completed",
                    "{:?}",
                    view["turns"][0]["error"]
                );
                let answer: String = view["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|i| i["role"] == "assistant")
                    .map(|i| i["text"].as_str().unwrap())
                    .collect();
                assert_eq!(answer, expected);
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn configured_peers_chat_and_resume_without_host_files_or_login() {
    let has = |paths: &[&str]| paths.iter().any(|p| Path::new(p).is_file());
    if !has(&["/usr/bin/sandbox-exec", "/usr/bin/bwrap", "/bin/bwrap"])
        || !has(&["/opt/homebrew/bin/node", "/usr/bin/node", "/bin/node"])
    {
        eprintln!("Requires Node and sandbox-exec or Bubblewrap");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("outside"), "not readable").unwrap();
    let mut server = boot(root.path(), true).await;
    let list = server.ok("agent.list", json!({})).await;
    let mut chats = Vec::new();
    for (agent, model, version) in AGENTS {
        assert!(
            list["agents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["agent"] == agent
                    && a["available"] == true
                    && a["requiresAccount"] == true)
        );
        let saved = server.ok("account.save", account(agent)).await;
        let id = &saved["accountId"];
        let inspection = server
            .ok("agent.inspect", json!({"agent":agent,"accountId":id}))
            .await;
        assert_eq!(inspection["version"], version);
        assert_eq!(inspection["status"], "networkDisabled");
        assert_eq!(inspection["ready"], false);
        let grant = server
            .ok(
                "client.issue",
                json!({"requestId":format!("grant-{agent}"),"accountId":id,"scopes":["read","run"]}),
            )
            .await;
        let token = grant["token"].as_str().unwrap();
        let start = json!({"requestId":agent,"accountId":id,"model":model,"prompt":"first"});
        let receipt = server.ok_as(token, "thread.start", start.clone()).await;
        completed(&server, &receipt, "new [redacted]").await;
        assert_eq!(server.ok_as(token, "thread.start", start).await, receipt);
        chats.push((agent, token.to_owned(), receipt));
    }
    server.child.kill().await.unwrap();
    let mut server = boot(root.path(), true).await;
    for (agent, token, first) in chats {
        let mut follow = json!({"requestId":format!("follow-{agent}"),"threadId":first["threadId"],"prompt":"next"});
        follow["access"] = json!("read");
        server
            .reject_as(&token, "turn.start", follow.clone(), "forbidden")
            .await;
        follow["access"] = json!("none");
        let receipt = server.ok_as(&token, "turn.start", follow).await;
        completed(&server, &receipt, "resumed [redacted]").await;
    }
    server.child.kill().await.unwrap();
}

const PEER: &str = r#"#!/usr/bin/env node
import assert from "node:assert/strict";
import fs from "node:fs";
import readline from "node:readline";
const gemini = process.argv[1].endsWith("/gemini.mjs");
const args = process.argv.slice(2);
const key = process.env.GEMINI_API_KEY;
for (const name of ["LIL_CODE_TOKEN","OPENAI_API_KEY","GOOGLE_API_KEY"]) assert(!process.env[name]);
assert.deepEqual(fs.readdirSync("."), []);
assert.throws(() => fs.writeFileSync("./unexpected","forbidden"));
assert.throws(() => fs.readFileSync(new URL("outside",import.meta.url)));
if (args[0] === "--version") {
  assert(!key);
  console.log(gemini ? "0.74.0" : "1.5.32");
  process.exit(0);
}
assert.deepEqual(args, gemini ? ["--acp"] : ["acp","--disable-telemetry"]);
assert.equal(key, gemini ? "fixture-only-gemini" : "fixture-only-antigravity");
const model = gemini ? "gemini-2.5-flash" : "gemini-3.1-pro";
if (gemini) {
  assert.equal(process.env.GEMINI_CLI_HOME,process.env.HOME);
  const raw = fs.readFileSync(process.env.HOME + "/.gemini/settings.json","utf8");
  assert(!raw.includes(key));
  const settings = JSON.parse(raw);
  assert.equal(settings.security.auth.selectedType,"gemini-api-key");
  assert.equal(settings.model.name,model);
  assert.equal(settings.telemetry.enabled,false);
}
const sessionId = "fixture-session";
const input = readline.createInterface({input:process.stdin})[Symbol.asyncIterator]();
const recv = async () => JSON.parse((await input.next()).value);
const send = data => console.log(JSON.stringify({jsonrpc:"2.0",...data}));
const reply = (request,result) => send({id:request.id,result});
const init = await recv();
assert.equal(init.method, "initialize");
assert.deepEqual(init.params.clientCapabilities, {});
reply(init, {protocolVersion:1, authMethods:[{id:"gemini-api-key", name:"API key"}],
  agentCapabilities:gemini ? {loadSession:true} : {sessionCapabilities:{resume:{}}}});
if (!gemini) {
  const auth = await recv();
  assert.equal(auth.method,"authenticate");
  assert.deepEqual(auth.params,{methodId:"gemini-api-key"});
  reply(auth,{});
}
const open = await recv();
assert.equal(open.params.cwd, process.cwd());
assert.deepEqual(open.params.mcpServers, []);
const resumed = open.method !== "session/new";
if (resumed) {
  assert.equal(open.method,gemini ? "session/load" : "session/resume");
  assert.equal(open.params.sessionId,sessionId);
}
const state = gemini ? {models:{currentModelId:model, availableModels:[{modelId:model}]}}
  : {configOptions:[{id:"model",type:"select",currentValue:model,options:[{value:model}]}]};
reply(open,{sessionId,...state});
const turn = await recv();
assert.equal(turn.method,"session/prompt");
assert.equal(turn.params.prompt[0].text,resumed ? "next" : "first");
send({method:"session/request_permission", id:"tool", params:{sessionId,
  toolCall:{toolCallId:"shell", kind:"execute"}, options:[{optionId:"once",kind:"allow_once"}]}});
assert.equal((await recv()).result.outcome.outcome,"cancelled");
for (const text of [resumed ? "resumed " : "new ", key.slice(0,8),key.slice(8)]) {
  send({method:"session/update",params:{sessionId, update:{
    sessionUpdate:"agent_message_chunk",content:{type:"text",text}}}});
}
reply(turn,{stopReason:"end_turn"});
"#;
