use super::{next, scenario};

fn request(n: u32, method: &str, result: &str) -> String {
    let line = next();
    assert!(line.contains(&format!(r#""method":"{method}""#)));
    assert!(line.contains(&format!(r#""id":{n},"#)));
    println!(r#"{{"id":{n},"result":{result}}}"#);
    line
}

pub(super) fn run() {
    request(1, "initialize", "{}");
    assert!(next().contains("initialized"));
    let mut turn = 0;
    loop {
        let thread = format!("fixture-thread-{turn}");
        let ids = format!(r#""threadId":"{thread}","turnId":"t{turn}""#);
        let prompt = start(turn, &thread, &ids);
        let text = scenario(&prompt, false, |n, tool, args, ok| {
            call(&ids, turn * 10 + u32::from(n), tool, args, ok)
        });
        println!(
            r#"{{"method":"item/completed","params":{{{ids},"item":{{"id":"m","type":"agentMessage","text":"Working {text}"}}}}}}"#
        );
        println!(
            r#"{{"method":"turn/completed","params":{{"threadId":"{thread}","turn":{{"id":"t{turn}","status":"completed"}}}}}}"#
        );
        turn += 1;
    }
}

fn start(turn: u32, thread_id: &str, ids: &str) -> String {
    let base = 64 * turn;
    request(
        base + 2,
        "config/read",
        r#"{"config":{"cli_auth_credentials_store":"file","sandbox_mode":"read-only","approval_policy":"never","web_search":"disabled","model_provider":"openai","features":{"hooks":false,"shell_tool":false,"unified_exec":false,"view_image":false,"apps":false,"plugins":false,"multi_agent":false,"code_mode":false,"js_repl":false,"memories":false,"image_generation":false,"browser_use":false,"computer_use":false}}}"#,
    );
    let read = request(
        base + 3,
        "account/read",
        r#"{"account":{"type":"chatgpt"},"requiresOpenaiAuth":true}"#,
    );
    assert!(read.contains(r#""refreshToken":false"#));
    request(
        base + 20,
        "model/list",
        r#"{"data":[{"model":"sample","isDefault":true,"hidden":false,"inputModalities":["text"]}],"nextCursor":null}"#,
    );
    let cwd = std::env::current_dir().unwrap();
    let start = next();
    assert!(start.contains(r#""method":"thread/start""#));
    let id = base + 4;
    assert!(start.contains(&format!(r#""id":{id},"#)));
    let project = start.contains(r#""dynamicTools":"#);
    assert!(project || turn == 0);
    let thread = format!(
        r#"{{"id":"{thread_id}","model":"sample","modelProvider":"openai","ephemeral":{project},"environments":[],"cwd":{cwd:?}}}"#
    );
    println!(
        r#"{{"id":{id},"result":{{"isolatedDynamicTools":{project},"thread":{thread},"cwd":{cwd:?},"model":"sample","modelProvider":"openai","approvalPolicy":"never","approvalsReviewer":"user","sandbox":{{"type":"readOnly","networkAccess":false}}}}}}"#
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
    request(
        base + 7,
        "thread/read",
        &format!(r#"{{"thread":{thread}}}"#),
    );
    let prompt = request(
        base + 5,
        "turn/start",
        &format!(r#"{{"turn":{{"id":"t{turn}","status":"inProgress"}}}}"#),
    );
    assert!(prompt.contains(&format!(r#""threadId":"{thread_id}""#)));
    assert!(prompt.contains(r#""model":"sample""#));
    assert!(prompt.contains(r#""environments":[]"#));
    let current = prompt.rsplit("Current request:").next().unwrap();
    assert_eq!(project, !current.contains("text only"));
    let edit = project && !current.contains("follow up read-only");
    for name in ["run_command", "write_file", "create_file"] {
        assert_eq!(start.contains(&format!(r#""name":"{name}""#)), edit);
    }
    println!(
        r#"{{"method":"item/agentMessage/delta","params":{{{ids},"itemId":"m","delta":"Working "}}}}"#
    );
    prompt
}

fn call(ids: &str, n: u32, tool: &str, args: &str, ok: bool) -> String {
    let fields = format!(r#""tool":"{tool}","arguments":{args}"#);
    println!(
        r#"{{"method":"item/started","params":{{{ids},"item":{{"type":"dynamicToolCall","id":"c{n}","status":"inProgress",{fields}}}}}}}"#
    );
    println!(
        r#"{{"method":"item/tool/call","id":{n},"params":{{{ids},"callId":"c{n}",{fields}}}}}"#
    );
    let response = next();
    assert!(response.contains(&format!(r#""id":{n},"#)));
    assert!(response.contains(&format!(r#""success":{ok}"#)));
    println!(
        r#"{{"method":"item/completed","params":{{{ids},"item":{{"type":"dynamicToolCall","id":"c{n}","status":"completed",{fields}}}}}}}"#
    );
    response
}
