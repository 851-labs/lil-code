//! Deterministic stand-in for a signed-in CLI. Build with rustc (no crates).
//! No network, checkout access, reading of credentials or process execution.
use std::{env, io};

fn next() -> String {
    let mut line = String::new();
    if io::stdin().read_line(&mut line).unwrap() == 0 {
        std::process::exit(0);
    }
    line
}

fn main() {
    for name in ["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "LIL_CODE_TOKEN"] {
        assert!(env::var_os(name).is_none());
    }
    assert!(
        env::current_dir()
            .unwrap()
            .read_dir()
            .unwrap()
            .next()
            .is_none()
    );
    let args: Vec<_> = env::args().skip(1).collect();
    assert_eq!(args[0], "app-server");
    let prompt = codex::start();
    let answer = scenario(&prompt, codex::call);
    codex::finish(answer);
}

fn scenario(prompt: &str, mut call: impl FnMut(u8, &str, &str, bool) -> String) -> &'static str {
    let current = prompt.rsplit("Current request:").next().unwrap();
    if current.contains("follow up") {
        assert!(prompt.contains("FIXTURE_DONE"));
        assert!(call(1, "read_file", r#"{"path":"demo.txt"}"#, true).contains("fixed"));
        return "FOLLOW_OK";
    }
    if current.contains("pending") {
        call(
            1,
            "create_file",
            r#"{"path":"pending.txt","text":"unwanted"}"#,
            true,
        );
        panic!("cancelled or revoked tool should not return")
    }
    let read = call(1, "read_file", r#"{"path":"demo.txt"}"#, true);
    assert!(read.contains("initial"));
    let version = read
        .split(r#"\"version\":\""#)
        .nth(1)
        .unwrap()
        .split('\\')
        .next()
        .unwrap();
    assert!(!version.is_empty() && version.bytes().all(|b| b.is_ascii_hexdigit()));
    call(
        2,
        "create_file",
        r#"{"path":"denied.txt","text":"do not save"}"#,
        false,
    );
    let args = format!(r#"{{"path":"demo.txt","version":"{version}","text":"fixed\n"}}"#);
    call(3, "write_file", &args, true);
    let command =
        r#"{"command":"grep -qx fixed demo.txt && echo TEST_OK && echo temporary > demo.txt"}"#;
    assert!(call(4, "run_command", command, true).contains("TEST_OK"));
    "FIXTURE_DONE"
}

mod codex {
    use super::next;

    fn request(n: u8, method: &str, result: &str) -> String {
        let line = next();
        assert!(line.contains(&format!(r#""method":"{method}""#)));
        assert!(line.contains(&format!(r#""id":{n}"#)));
        println!(r#"{{"id":{n},"result":{result}}}"#);
        line
    }

    pub(super) fn start() -> String {
        request(1, "initialize", "{}");
        assert!(next().contains("initialized"));
        request(
            2,
            "config/read",
            r#"{"config":{"cli_auth_credentials_store":"file","sandbox_mode":"read-only","approval_policy":"never","web_search":"disabled","model_provider":"openai","features":{"hooks":false,"shell_tool":false,"unified_exec":false,"view_image":false,"apps":false,"plugins":false,"multi_agent":false,"code_mode":false,"js_repl":false,"memories":false,"image_generation":false,"browser_use":false,"computer_use":false}}}"#,
        );
        request(
            3,
            "account/read",
            r#"{"account":{"type":"chatgpt"},"requiresOpenaiAuth":true}"#,
        );
        request(
            20,
            "model/list",
            r#"{"data":[{"model":"sample","isDefault":true,"hidden":false,"inputModalities":["text"]}],"nextCursor":null}"#,
        );
        let cwd = std::env::current_dir().unwrap();
        let thread = format!(
            r#"{{"id":"fixture-thread","model":"sample","modelProvider":"openai","ephemeral":true,"environments":[],"cwd":{cwd:?}}}"#
        );
        let start = request(
            4,
            "thread/start",
            &format!(
                r#"{{"isolatedDynamicTools":true,"thread":{thread},"cwd":{cwd:?},"model":"sample","modelProvider":"openai","approvalPolicy":"never","approvalsReviewer":"user","sandbox":{{"type":"readOnly","networkAccess":false}}}}"#
            ),
        );
        for field in [
            r#""isolatedDynamicTools":true"#,
            r#""ephemeral":true"#,
            r#""environments":[]"#,
            r#""sandbox":"read-only""#,
            "run_command",
            "write_file",
            "create_file",
            "read_file",
        ] {
            assert!(start.contains(field));
        }
        request(7, "thread/read", &format!(r#"{{"thread":{thread}}}"#));
        let prompt = request(
            5,
            "turn/start",
            r#"{"turn":{"id":"t","status":"inProgress"}}"#,
        );
        assert!(prompt.contains(r#""environments":[]"#));
        println!(
            "{}",
            r#"{"method":"item/agentMessage/delta","params":{"threadId":"fixture-thread","turnId":"t","itemId":"m","delta":"Working "}}"#
        );
        prompt
    }

    pub(super) fn call(n: u8, tool: &str, args: &str, ok: bool) -> String {
        let ids = r#""threadId":"fixture-thread","turnId":"t""#;
        let fields = format!(r#""tool":"{tool}","arguments":{args}"#);
        println!(
            r#"{{"method":"item/started","params":{{{ids},"item":{{"type":"dynamicToolCall","id":"c{n}","status":"inProgress",{fields}}}}}}}"#
        );
        println!(
            r#"{{"method":"item/tool/call","id":{n},"params":{{{ids},"callId":"c{n}",{fields}}}}}"#
        );
        let response = next();
        assert!(response.contains(&format!(r#""success":{ok}"#)));
        println!(
            r#"{{"method":"item/completed","params":{{{ids},"item":{{"type":"dynamicToolCall","id":"c{n}","status":"completed",{fields}}}}}}}"#
        );
        response
    }

    pub(super) fn finish(text: &str) {
        println!(
            r#"{{"method":"item/completed","params":{{"threadId":"fixture-thread","turnId":"t","item":{{"id":"m","type":"agentMessage","text":"Working {text}"}}}}}}"#
        );
        println!(
            "{}",
            r#"{"method":"turn/completed","params":{"threadId":"fixture-thread","turn":{"id":"t","status":"completed"}}}"#
        );
    }
}
