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
        let uri = reqwest::Url::parse(&std::env::var(key).unwrap()).unwrap();
        assert_eq!(uri.scheme(), "about");
        assert!(uri.host().is_none());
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
    let Ok(case) = std::env::var("LIL_TEST_SCENARIO") else {
        return;
    };
    let cwd = std::env::current_dir().unwrap();
    check_sandbox(&cwd);
    println!("\nready");
    let mut resumed = false;
    let mut verified = false;
    let mut model_selected = false;
    let mut rejected = false;
    for line in std::io::stdin().lock().lines() {
        assert!(!rejected, "client continued after a rejected RPC in {case}");
        let msg: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let p = &msg["params"];
        let reply = |result: Value| println!("{}", json!({"id":msg["id"],"result":result}));
        let thread = "fixture";
        let model = if case == "resume" { "other" } else { "sample" };
        let method = msg["method"].as_str().unwrap();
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
                reply(json!({"account":account,"requiresOpenaiAuth":true}))
            }
            "model/list" => {
                assert_eq!(p["modelProvider"], "openai");
                assert_eq!(p["includeHidden"], false);
                if p["cursor"].is_null() {
                    reply(model_page("sample", true, Some("more")));
                } else {
                    assert_eq!(p["cursor"], "more");
                    reply(model_page("other", false, None));
                }
                model_selected = true;
            }
            "thread/start" | "thread/resume" => {
                assert!(model_selected);
                assert_eq!(p["model"], model);
                assert_eq!(p["sandbox"], "read-only");
                assert_eq!(p["approvalPolicy"], "never");
                assert_eq!(p["cwd"], json!(cwd));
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
                assert!(resumed);
                assert_eq!(p["environments"], json!([]));
                resumed = false;
                reply(json!({}));
            }
            "thread/read" => {
                assert!(!resumed);
                let envs = if case == "executor" {
                    json!([{"environmentId":"local"}])
                } else {
                    json!([])
                };
                reply(json!({"thread": {
                    "id": thread,
                    "model": model,
                    "modelProvider": "openai",
                    "cwd": cwd,
                    "environments": envs
                }}));
                verified = true;
            }
            "turn/start" => {
                assert!(verified);
                assert_eq!(p["environments"], json!([]));
                assert_eq!(p["model"], model);
                assert_eq!(p["input"], json!([{"type":"text","text":"test message"}]));
                assert_eq!(
                    p["sandboxPolicy"],
                    json!({"type":"readOnly","networkAccess":false})
                );
                stream_turn(&case, thread, reply);
            }
            _ => panic!("unexpected native method"),
        }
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
    if case == "cancel" {
        return;
    }
    notify(
        "item/completed",
        json!({
            "threadId": thread,
            "turnId": "t",
            "item": {"id": "msg", "type": "agentMessage", "text": "hello world"}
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
