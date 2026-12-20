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
    let start = next();
    assert!(start.contains(r#""method":"thread/start""#));
    assert!(start.contains(r#""id":4"#));
    let project = start.contains(r#""dynamicTools":"#);
    let thread = format!(
        r#"{{"id":"fixture-thread","model":"sample","modelProvider":"openai","ephemeral":{project},"environments":[],"cwd":{cwd:?}}}"#
    );
    println!(
        r#"{{"id":4,"result":{{"isolatedDynamicTools":{project},"thread":{thread},"cwd":{cwd:?},"model":"sample","modelProvider":"openai","approvalPolicy":"never","approvalsReviewer":"user","sandbox":{{"type":"readOnly","networkAccess":false}}}}}}"#
    );
    assert!(start.contains(r#""environments":[]"#));
    assert!(start.contains(r#""sandbox":"read-only""#));
    for field in [
        r#""isolatedDynamicTools":true"#,
        r#""ephemeral":true"#,
        r#""name":"read_file""#,
        r#""name":"list_files""#,
        r#""name":"search_files""#,
    ] {
        assert_eq!(start.contains(field), project);
    }
    request(7, "thread/read", &format!(r#"{{"thread":{thread}}}"#));
    let prompt = request(
        5,
        "turn/start",
        r#"{"turn":{"id":"t","status":"inProgress"}}"#,
    );
    assert!(prompt.contains(r#""environments":[]"#));
    let current = prompt.rsplit("Current request:").next().unwrap();
    assert_eq!(project, !current.contains("text only"));
    let edit = project && !current.contains("follow up read-only");
    for name in ["run_command", "write_file", "create_file"] {
        assert_eq!(start.contains(&format!(r#""name":"{name}""#)), edit);
    }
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
