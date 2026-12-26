//! A network-free Codex peer running in a child copy of the test binary.
use super::config;
use serde_json::{Value, json};
use std::{fs, io::BufRead, path::Path};

fn check_sandbox(cwd: &Path) {
    let home = std::env::home_dir().unwrap();
    assert_eq!(std::env::var("PATH").unwrap(), "/nonexistent");
    assert!(std::env::var_os("OPENAI_API_KEY").is_none());
    assert!(std::env::var_os("CODEX_API_KEY").is_none());
    for key in [
        "CODEX_REFRESH_TOKEN_URL_OVERRIDE",
        "CODEX_REVOKE_TOKEN_URL_OVERRIDE",
    ] {
        assert_eq!(std::env::var(key).unwrap(), "about:blank");
    }
    assert!(
        std::process::Command::new("/bin/sh")
            .args(["-c", "true"])
            .status()
            .is_err()
    );
    assert!(fs::write(cwd.join("unexpected"), "x").is_err());
    assert!(fs::read(cwd.parent().unwrap().join("source/config.toml")).is_err());
    let link = home.join(".codex/auth.json");
    assert_eq!(link.metadata().unwrap().len(), 8);
    assert!(fs::File::options().write(true).open(link).is_err());
}

pub(super) fn run() {
    let Ok(case) = std::env::var("MISO_TEST_SCENARIO") else {
        return;
    };
    let cwd = std::env::current_dir().unwrap();
    check_sandbox(&cwd);
    println!("\nready");
    let mut ids = std::collections::HashSet::new();
    let mut round = 0;
    let mut resumed = false;
    let mut verified = false;
    let mut model_selected = false;
    let mut rejected = false;
    let project = case.starts_with("project");
    for line in std::io::stdin().lock().lines() {
        assert!(!rejected, "client continued after a rejected RPC in {case}");
        let msg: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let p = &msg["params"];
        let reply = |result: Value| println!("{}", json!({"id":msg["id"],"result":result}));
        let warm = round != 0;
        let shared = round == 1 && case.starts_with("warm-shared");
        let thread = if warm && project && case != "project-warm-duplicate"
            || shared && case == "warm-shared"
        {
            "second"
        } else {
            "fixture"
        };
        let model = if case == "resume" { "other" } else { "sample" };
        if project && msg.get("method").is_none() {
            assert_eq!(msg["id"], 0);
            assert_eq!(
                msg["result"],
                json!({"contentItems":[{"type":"inputText","text":"owner reply"}],"success":true})
            );
            println!(
                "{}",
                json!({"method":"item/completed","params":{
                    "threadId":thread,"turnId":"t","item":{
                        "type":"dynamicToolCall","id":"call","status":"completed","contentItems":[{"type":"inputText","text":"private echo"}]
                    }
                }})
            );
            println!(
                "{}",
                json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"t","status":"completed"}}})
            );
            continue;
        }
        let method = msg["method"].as_str().unwrap();
        if let Some(n) = msg.get("id") {
            assert!(ids.insert(n.clone()), "Reused RPC ID for {method}");
        }
        if warm {
            assert!(!matches!(
                method,
                "initialize" | "initialized" | "thread/resume"
            ));
        }
        if let Some(frame) = verification_failure(&case, method, &msg["id"]) {
            println!("{frame}");
            rejected = true;
            continue;
        }
        match method {
            "initialize" => reply(json!({"userAgent":"fixture"})),
            "initialized" => {}
            "config/read" => {
                assert_eq!(p["cwd"], json!(cwd));
                if verified {
                    assert!(case.contains("warm"));
                    round += 1;
                    resumed = !project && !(round == 1 && case.starts_with("warm-shared"));
                    verified = false;
                    model_selected = false;
                }
                if round != 0 && case == "warm-closed" {
                    println!(
                        "{}",
                        json!({"method":"thread/closed","params":{"threadId":thread}})
                    );
                    rejected = true;
                    continue;
                }
                if round != 0 && case == "warm-old-reply" {
                    println!("{}", json!({"id":2,"result":config()}));
                    rejected = true;
                    continue;
                }
                reply(config())
            }
            "account/read" => {
                assert_eq!(*p, json!({"refreshToken":false}));
                if case == "account-error" {
                    println!(
                        "{}",
                        json!({"id":msg["id"],"error":{"code":-32603,"message":"private auth details"}})
                    );
                    continue;
                }
                let account = match case.as_str() {
                    "logged-out" => Value::Null,
                    "api-key" => json!({"type":"apiKey"}),
                    _ => {
                        json!({"type":"chatgpt","email":"ignored@example.invalid","planType":"plus"})
                    }
                };
                let user = if warm && case == "warm-user" {
                    rejected = true;
                    "another"
                } else {
                    "sample"
                };
                reply(json!({"account":account,"requiresOpenaiAuth":true,"userId":user}))
            }
            "model/list" => {
                assert_eq!(p["modelProvider"], "openai");
                assert_eq!(p["includeHidden"], false);
                if warm && case == "warm-model" {
                    rejected = true;
                    reply(model_page("other", true, None));
                    continue;
                }
                if p["cursor"].is_null() {
                    reply(model_page("sample", true, Some("more")));
                } else {
                    assert_eq!(p["cursor"], "more");
                    reply(model_page("other", false, None));
                }
                model_selected = true;
            }
            "thread/start" | "thread/resume" => {
                assert!(!warm || project || shared, "Live chat reopened");
                assert!(model_selected);
                assert_eq!(p["model"], model);
                assert_eq!(p["sandbox"], "read-only");
                assert_eq!(p["approvalPolicy"], "never");
                assert_eq!(p["cwd"], json!(cwd));
                if project {
                    assert_eq!(msg["method"], "thread/start");
                    assert!(p.get("threadId").is_none());
                    assert_eq!(p["ephemeral"], true);
                    assert_eq!(p["isolatedDynamicTools"], true);
                    let tools = p["dynamicTools"].as_array().unwrap();
                    if case.starts_with("project-read") {
                        let names: Vec<_> = tools
                            .iter()
                            .map(|tool| tool["name"].as_str().unwrap())
                            .collect();
                        assert_eq!(names, ["list_files", "search_files", "read_file"]);
                    } else {
                        assert_eq!(tools.len(), 6);
                    }
                    assert!(p["baseInstructions"].is_string());
                } else {
                    assert!(p.get("dynamicTools").is_none());
                }
                if case.starts_with("resume") {
                    assert_eq!(msg["method"], "thread/resume");
                    assert_eq!(p["threadId"], thread);
                    assert_eq!(p["excludeTurns"], true);
                    if matches!(
                        case.as_str(),
                        "resume-missing" | "resume-error" | "resume-wrong-id"
                    ) {
                        let id = if case == "resume-wrong-id" {
                            json!(-1)
                        } else {
                            msg["id"].clone()
                        };
                        let code = if case == "resume-error" {
                            -32603
                        } else {
                            -32602
                        };
                        println!(
                            "{}",
                            json!({
                                "id": id,
                                "error": {"code": code, "message": "private session details"}
                            })
                        );
                        rejected = true;
                        continue;
                    }
                    resumed = true;
                } else {
                    assert_eq!(msg["method"], "thread/start");
                    assert_eq!(p["environments"], json!([]));
                }
                reply(json!({
                    "isolatedDynamicTools": project && case != "project-old",
                    "thread": {"id": thread},
                    "model": model,
                    "modelProvider": "openai",
                    "cwd": cwd,
                    "approvalPolicy": "never",
                    "approvalsReviewer": "user",
                    "sandbox": {"type": "readOnly", "networkAccess": false}
                }))
            }
            "thread/settings/update" => {
                assert!(resumed && model_selected);
                assert_eq!(p["threadId"], thread);
                assert_eq!(p["environments"], json!([]));
                resumed = false;
                reply(json!({}));
            }
            "thread/read" => {
                assert_ne!(case, "project-old");
                assert!(!resumed);
                assert_eq!(p["threadId"], thread);
                let envs = if case == "executor" || warm && case == "warm-executor" {
                    json!([{"environmentId":"local"}])
                } else {
                    json!([])
                };
                let status = if warm && case == "warm-busy" {
                    "active"
                } else {
                    "idle"
                };
                reply(json!({"thread": {
                    "id": thread,
                    "status":{"type":status},
                    "ephemeral": project && case != "project-persisted",
                    "model": model,
                    "modelProvider": "openai",
                    "cwd": cwd,
                    "environments": envs
                }}));
                verified = true;
            }
            "turn/start" => {
                assert!(verified);
                assert_eq!(p["threadId"], thread);
                if warm {
                    assert!(matches!(
                        case.as_str(),
                        "warm" | "project-warm" | "warm-duplicate" | "warm-shared"
                    ));
                }
                assert_ne!(case, "project-persisted");
                assert_eq!(p["environments"], json!([]));
                assert_eq!(p["model"], model);
                assert_eq!(p["input"], json!([{"type":"text","text":"test message"}]));
                assert_eq!(
                    p["sandboxPolicy"],
                    json!({"type":"readOnly","networkAccess":false})
                );
                if matches!(case.as_str(), "project" | "start") {
                    for method in ["item/started", "item/completed"] {
                        println!(
                            "{}",
                            json!({"method":method,"params":{
                                "threadId":thread,"turnId":"t","item":{"type":"contextCompaction","id":"compact"}
                            }})
                        );
                    }
                }
                if project {
                    let (tool, args) = if case == "project-read-forced-command" {
                        ("run_command", json!({"command":"test"}))
                    } else {
                        ("read_file", json!({"path":"demo.txt"}))
                    };
                    let mut request = json!({"method":"item/tool/call","id":0,"params":{
                        "threadId":thread,"turnId":"t","callId":"call","tool":tool,"arguments":args
                    }});
                    if case == "project-wrong-turn" {
                        request["params"]["turnId"] = json!("other");
                    }
                    println!(
                        "{}",
                        json!({"method":"item/started","params":{
                            "threadId":thread,"turnId":"t","item":{
                                "type":"dynamicToolCall","id":"call","tool":tool,"arguments":args,"status":"inProgress"
                            }
                        }})
                    );
                    println!("{request}");
                    if warm {
                        println!(
                            "{}",
                            json!({"method":"turn/completed","params":{
                                "threadId":"fixture","turn":{"id":"t","status":"completed"}
                            }})
                        );
                    }
                    if case == "project-withdrawn" {
                        println!(
                            "{}",
                            json!({"method":"serverRequest/resolved","params":{"threadId":thread,"requestId":0}})
                        );
                    }
                    if case == "project-duplicate" {
                        println!("{request}");
                    }
                    reply(json!({"turn":{"id":"t","status":"inProgress"}}));
                } else if warm {
                    stream_followup(&case, thread, reply);
                } else {
                    stream_turn(&case, thread, reply);
                }
            }
            _ => panic!("unexpected native method"),
        }
    }
}

// A late delta and completion must not affect the current turn. The
// second chat even reuses the first chat's turn ID on another thread.
fn stream_followup(case: &str, thread: &str, reply: impl FnOnce(Value)) {
    let send = |thread: &str, turn: &str, text: &str| {
        println!(
            "{}",
            json!({"method":"item/agentMessage/delta","params":{
                "threadId":thread,"turnId":turn,"itemId":"msg","delta":text
            }})
        );
        println!(
            "{}",
            json!({"method":"turn/completed","params":{
                "threadId":thread,"turn":{"id":turn,"status":"completed"}
            }})
        );
    };
    send("fixture", "t", "stale");
    let turn = if case == "warm-duplicate" || thread == "second" {
        "t"
    } else {
        "new"
    };
    reply(json!({"turn":{"id":turn,"status":"inProgress"}}));
    if case != "warm-duplicate" {
        send(
            thread,
            turn,
            if thread == "second" { "second" } else { "new" },
        );
    }
}

fn verification_failure(case: &str, method: &str, id: &Value) -> Option<Value> {
    match (case, method) {
        ("read-signed-out", "thread/read") | ("resume-signed-out", "thread/settings/update") => {
            Some(json!({"method": "account/updated", "params": {"authMode": null}}))
        }
        ("read-error", "thread/read") | ("resume-settings-error", "thread/settings/update") => {
            Some(json!({"id": id, "error": {"code": -32603, "message": "reauth_required"}}))
        }
        _ => None,
    }
}

fn model_page(name: &str, default: bool, cursor: Option<&str>) -> Value {
    json!({
        "data": [{
            "model": name,
            "isDefault": default,
            "hidden": false,
            "inputModalities": ["text"]
        }],
        "nextCursor": cursor
    })
}

// A provider may send notifications before acknowledging turn/start.
fn stream_turn(case: &str, thread: &str, reply: impl FnOnce(Value)) {
    let notify = |method: &str, params: Value| {
        println!("{}", json!({"method": method, "params": params}));
    };
    let auth = json!({"codexErrorInfo":"unauthorized","message":"private auth details"});
    if case == "stale-auth" {
        notify(
            "error",
            json!({"threadId":thread,"turnId":"t","error":auth,"willRetry":true}),
        );
        notify(
            "turn/completed",
            json!({"threadId":thread,
            "turn":{"id":"other","status":"failed","error":auth}}),
        );
    }
    if case == "expired" {
        reply(json!({"turn":{"id":"t","status":"inProgress"}}));
        notify(
            "turn/completed",
            json!({"threadId":thread,
            "turn":{"id":"t","status":"failed","error":auth}}),
        );
        return;
    }
    if case == "tool" {
        notify(
            "item/started",
            json!({
                "threadId": thread,
                "turnId": "t",
                "item": {"id": "bad", "type": "commandExecution"}
            }),
        );
        return;
    }
    notify(
        "item/agentMessage/delta",
        json!({
            "threadId": thread,
            "turnId": "t",
            "itemId": "msg",
            "delta": "hello"
        }),
    );
    reply(json!({"turn": {"id": "t", "status": "inProgress"}}));
    if matches!(case, "cancel" | "warm-cancel") {
        return;
    }
    notify(
        "item/completed",
        json!({
            "threadId": thread,
            "turnId": "t",
            "item": {"id": "msg", "type": "agentMessage", "text": "hello world","phase":"final_answer"}
        }),
    );
    let status = if case == "interrupt" {
        "interrupted"
    } else {
        "completed"
    };
    notify(
        "turn/completed",
        json!({
            "threadId": thread,
            "turn": {"id": "t", "status": status}
        }),
    );
}
