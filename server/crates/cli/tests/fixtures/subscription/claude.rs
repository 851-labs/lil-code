use super::{next, scenario};

fn control(id: u32, message: &str) -> String {
    println!(
        r#"{{"type":"control_request","request_id":"req-{id}","request":{{"subtype":"mcp_message","server_name":"lilcode","message":{message}}}}}"#
    );
    let reply = next();
    assert!(reply.contains(&format!(r#""request_id":"req-{id}""#)));
    assert!(reply.contains(r#""subtype":"success""#));
    reply
}

pub(super) fn run(args: &[String]) {
    assert!(args.contains(&"--strict-mcp-config".to_string()));
    if args.contains(&"auth".to_string()) {
        assert!(args.ends_with(&["auth".into(), "status".into(), "--json".into()]));
        println!(r#"{{"loggedIn":true,"authMethod":"claude.ai"}}"#);
        return;
    }
    for pair in [
        ["--tools", ""],
        ["--permission-mode", "dontAsk"],
        ["--permission-prompts", "none"],
    ] {
        assert!(args.windows(2).any(|a| a == pair));
    }
    assert!(args.iter().any(|arg| arg == "--no-session-persistence"));
    assert!(
        !args
            .iter()
            .any(|arg| matches!(arg.as_str(), "--resume" | "--continue"))
    );
    let session = args
        .windows(2)
        .find(|pair| pair[0] == "--session-id")
        .map(|pair| pair[1].as_str());
    if let Some(id) = session {
        assert_eq!(id.len(), 36);
    }
    let list = if args.iter().any(|a| a == "--mcp-config") {
        Some(initialize(args))
    } else {
        assert!(
            !args
                .iter()
                .any(|a| a == "--allowedTools" || a.starts_with("mcp__"))
        );
        None
    };
    for turn in 0.. {
        let prompt = next();
        assert!(prompt.contains(r#""type":"user""#));
        assert!(prompt.contains(&format!(r#""session_id":"{}""#, session.unwrap_or(""))));
        let id = session.unwrap_or("s");
        if let Some(list) = &list {
            advertise(args, list, &prompt, id);
        } else {
            assert!(prompt.contains("text only"));
            println!(
                r#"{{"type":"system","subtype":"init","permissionMode":"dontAsk","session_id":"{id}","mcp_servers":[],"tools":[]}}"#
            );
        }
        let answer = scenario(&prompt, turn > 0, |n, name, args, ok| {
            assert!(list.is_some(), "Unexpected project tool");
            call(id, turn * 10 + u32::from(n), name, args, ok)
        });
        finish(id, answer);
        if session.is_none() {
            return;
        }
    }
}

fn initialize(args: &[String]) -> String {
    assert!(args.windows(2).any(|a| a
        == [
            "--mcp-config",
            r#"{"mcpServers":{"lilcode":{"name":"lilcode","type":"sdk"}}}"#
        ]));
    assert!(next().contains(r#""subtype":"initialize""#));
    control(
        0,
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
    );
    println!(
        r#"{{"type":"control_response","response":{{"request_id":"lil-init","subtype":"success","response":{{"current_permission_mode":"dontAsk"}}}}}}"#
    );
    control(
        1,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    );
    control(2, r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
}

fn advertise(args: &[String], list: &str, prompt: &str, session: &str) {
    let current = prompt.rsplit("Current request:").next().unwrap();
    let edit = !current.contains("follow up read-only");
    let names: Vec<_> = [
        "read_file",
        "search_files",
        "list_files",
        "create_file",
        "write_file",
        "run_command",
    ]
    .into_iter()
    .filter_map(|operation| {
        let allowed = edit || matches!(operation, "read_file" | "list_files" | "search_files");
        assert_eq!(list.contains(&format!(r#""name":"{operation}""#)), allowed);
        let name = format!("mcp__lilcode__{operation}");
        assert_eq!(args.contains(&name), allowed);
        allowed.then(|| format!("{name:?}"))
    })
    .collect();
    let tools = names.join(",");
    println!(
        r#"{{"type":"system","subtype":"init","permissionMode":"dontAsk","session_id":"{session}","mcp_servers":[{{"name":"lilcode","source":"sdk","status":"connected"}}],"tools":[{tools}]}}"#
    );
    println!(
        r#"{{"type":"stream_event","session_id":"{session}","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"Working "}}}}}}"#
    );
}

fn finish(session: &str, text: &str) {
    println!(
        r#"{{"type":"stream_event","session_id":"{session}","event":{{"type":"message_start"}}}}"#
    );
    println!(
        r#"{{"type":"assistant","session_id":"{session}","message":{{"role":"assistant","content":[{{"type":"text","text":"{text}"}}]}}}}"#
    );
    println!(
        r#"{{"type":"result","session_id":"{session}","subtype":"success","is_error":false,"result":"{text}","stop_reason":"end_turn","permission_denials":[]}}"#
    );
}

fn call(session: &str, n: u32, name: &str, args: &str, ok: bool) -> String {
    let tool = format!(r#""type":"tool_use","id":"t{n}","name":"mcp__lilcode__{name}""#);
    println!(
        r#"{{"type":"stream_event","session_id":"{session}","event":{{"type":"content_block_start","content_block":{{{tool},"input":{{}}}}}}}}"#
    );
    println!(
        r#"{{"type":"stream_event","session_id":"{session}","event":{{"type":"content_block_delta","delta":{{"type":"input_json_delta","partial_json":{args:?}}}}}}}"#
    );
    println!(
        r#"{{"type":"assistant","session_id":"{session}","message":{{"role":"assistant","content":[{{{tool},"input":{args}}}]}}}}"#
    );
    let id = n + 2;
    let message = format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}","arguments":{args},"_meta":{{"claudecode/toolUseId":"t{n}"}}}}}}"#
    );
    let result = control(id, &message);
    assert!(result.contains(&format!(r#""isError":{}"#, !ok)));
    println!(
        r#"{{"type":"user","session_id":"{session}","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t{n}","content":"untrusted echo"}}]}}}}"#
    );
    result
}
