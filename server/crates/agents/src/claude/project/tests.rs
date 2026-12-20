//! Negative checks for the two independently identified channels in stream-json.
use super::*;

fn init() -> Value {
    json!({"type":"system","subtype":"init","session_id":"s","permissionMode":"dontAsk",
        "tools":names(Access::Edit),"mcp_servers":[{"name":"lilcode","source":"sdk","status":"connected"}]})
}

fn announce() -> Value {
    json!({"type":"assistant","session_id":"s","message":{"role":"assistant","content":[
        {"id":"t","type":"tool_use","name":"mcp__lilcode__read_file","input":{"path":"x"}}
    ]}})
}

fn request(id: u8, method: &str, params: Value) -> Value {
    let mut message = json!({"method":method,"jsonrpc":"2.0","params":params});
    if !method.starts_with("notifications/") {
        message["id"] = id.into();
    }
    json!({"type":"control_request","request_id":format!("req-{id}"),
        "request":{"subtype":"mcp_message","server_name":"lilcode","message":message}})
}

fn call(id: u8) -> Value {
    request(
        id,
        "tools/call",
        json!({"name":"read_file","arguments":{"path":"x"},
        "_meta":{"claudecode/toolUseId":"t"}}),
    )
}

fn handshake(tools: &mut Tools) -> Bridge {
    let mut bridge = Bridge::default();
    assert!(!bridge.ready());
    for frame in [
        request(0, "initialize", json!({"protocolVersion":"2025-11-25"})),
        request(1, "notifications/initialized", json!({})),
        request(2, "tools/list", json!({})),
    ] {
        assert!(matches!(bridge.receive(tools, &frame), Ok(Next::Reply(_))));
    }
    assert!(!bridge.ready());
    let response = json!({"type":"control_response","response":{"subtype":"success",
        "request_id":"lil-init","response":{"current_permission_mode":"dontAsk"}}});
    assert!(matches!(
        bridge.receive(tools, &response),
        Ok(Next::Confirmed)
    ));
    assert!(bridge.ready());
    bridge
}

#[test]
fn read_only_has_exact_tools_in_the_cli_mcp_and_callback_paths() {
    let mut tools = Tools::new(Access::Read);
    let expected = [
        "mcp__lilcode__list_files",
        "mcp__lilcode__read_file",
        "mcp__lilcode__search_files",
    ];
    let mut cmd = Command::new("fixture");
    configure(&mut cmd, Access::Read);
    let allowed = cmd
        .as_std()
        .get_args()
        .skip(1)
        .take_while(|arg| *arg != "--mcp-config")
        .collect::<Vec<_>>();
    assert_eq!(allowed, expected);
    let mut frame = init();
    assert!(tools.initialize(&frame).is_err());
    frame["tools"] = json!(expected);
    tools.initialize(&frame).unwrap();
    let mut bridge = handshake(&mut tools);
    let Ok(Next::Reply(frame)) = bridge.receive(&mut tools, &request(3, "tools/list", json!({})))
    else {
        panic!("missing MCP tools")
    };
    assert_eq!(
        frame["response"]["response"]["mcp_response"]["result"]["tools"],
        json!(definitions(Access::Read))
    );
    tools.observe(&announce()).unwrap();
    assert!(matches!(
        bridge.receive(&mut tools, &call(4)),
        Ok(Next::Invoke(_))
    ));
    for (name, input) in [
        (
            "write_file",
            json!({"path":"x","text":"change","version":"v"}),
        ),
        ("create_file", json!({"path":"x","text":"new"})),
        ("run_command", json!({"command":"test"})),
    ] {
        let mut attempt = announce();
        let block = &mut attempt["message"]["content"][0];
        block["id"] = json!(name);
        block["name"] = json!(format!("{PREFIX}{name}"));
        block["input"] = input;
        assert!(tools.observe(&attempt).is_err(), "{name}");
    }
}

#[test]
fn only_a_connected_private_sdk_server_with_the_exact_tools_is_accepted() {
    let mut tools = Tools::new(Access::Edit);
    for (key, invalid) in [
        ("/tools/1", json!("Bash")),
        ("/mcp_servers/0/name", json!("other")),
        ("/mcp_servers/0/source", json!("project")),
        ("/mcp_servers/0/status", json!("failed")),
        ("/permissionMode", json!("acceptEdits")),
    ] {
        let mut frame = init();
        *frame.pointer_mut(key).unwrap() = invalid;
        assert!(
            Reply::default()
                .receive(&frame, &mut |_| Ok(()), Some(&mut tools))
                .is_err()
        );
    }
    assert!(Reply::default().handle(&init(), &mut |_| Ok(())).is_err());
    let mut bridge = Bridge::default();
    for frame in [
        call(0),
        request(1, "tools/list", json!({})),
        request(2, "initialize", json!({"protocolVersion":"future"})),
        json!({"type":"control_response","response":{"subtype":"success","request_id":"lil-init",
            "response":{"current_permission_mode":"bypassPermissions"}}}),
    ] {
        assert!(bridge.receive(&mut tools, &frame).is_err());
        assert!(!bridge.ready());
    }
}

#[test]
fn stale_replayed_or_changed_calls_cannot_be_dispatched() {
    for (path, invalid) in [
        ("/parent_tool_use_id", json!("child")),
        ("/request_id", json!("req-0")),
        ("/request/server_name", json!("other")),
        ("/request/message/id", json!(2)),
        ("/request/message/method", json!("tools/arbitrary")),
        ("/request/message/params/name", json!("list_files")),
        ("/request/message/params/arguments", json!({"path":"y"})),
        (
            "/request/message/params/arguments",
            json!({"path":"x","root":"elsewhere"}),
        ),
        (
            "/request/message/params/_meta/claudecode~1toolUseId",
            json!("another"),
        ),
    ] {
        let mut tools = Tools::new(Access::Edit);
        let mut bridge = handshake(&mut tools);
        assert!(tools.observe(&announce()).unwrap());
        let mut frame = call(3);
        if path == "/parent_tool_use_id" {
            frame["parent_tool_use_id"] = invalid;
        } else {
            *frame.pointer_mut(path).unwrap() = invalid;
        }
        assert!(bridge.receive(&mut tools, &frame).is_err(), "{path}");
    }
    let mut tools = Tools::new(Access::Edit);
    let mut bridge = handshake(&mut tools);
    assert!(bridge.receive(&mut tools, &call(3)).is_err());
    tools.observe(&announce()).unwrap();
    let Ok(Next::Invoke(c)) = bridge.receive(&mut tools, &call(4)) else {
        panic!("expected a call")
    };
    let response = c.address.reply(json!({"isError":false}));
    assert_eq!(response["response"]["request_id"], "req-4");
    assert_eq!(response["response"]["response"]["mcp_response"]["id"], 4);
    assert!(bridge.receive(&mut tools, &call(5)).is_err());
    assert!(tools.observe(&announce()).is_err());
}

#[test]
fn a_different_session_or_changed_streamed_input_cannot_announce_an_operation() {
    let mut reply = Reply::default();
    let mut tools = Tools::new(Access::Edit);
    let mut receive = |value: &Value| {
        reply.receive(
            value,
            &mut |_| panic!("unexpected output"),
            Some(&mut tools),
        )
    };
    assert!(receive(&announce()).is_err());
    assert!(!receive(&init()).unwrap());
    for key in ["session_id", "agent_id", "parent_tool_use_id"] {
        let mut frame = announce();
        frame[key] = "other".into();
        assert!(receive(&frame).is_err());
    }
    let start = json!({"type":"stream_event","session_id":"s","event":{"type":"content_block_start",
        "content_block":{"type":"tool_use","id":"t","name":"mcp__lilcode__read_file"}}});
    let delta = json!({"type":"stream_event","session_id":"s","event":{"type":"content_block_delta",
        "delta":{"type":"input_json_delta","partial_json":"{\"path\":\"y\"}"}}});
    assert!(!receive(&start).unwrap());
    assert!(!receive(&delta).unwrap());
    assert!(receive(&announce()).is_err());
    assert!(
        tools
            .calls
            .take("t", "read_file", &json!({"path":"x"}))
            .is_err()
    );
}

#[test]
fn cancellation_and_forged_results_do_not_resolve_an_operation() {
    let mut tools = Tools::new(Access::Edit);
    let mut bridge = handshake(&mut tools);
    for frame in [
        request(3, "notifications/cancelled", json!({"requestId":3})),
        json!({"type":"control_cancel_request","request_id":"req-3"}),
    ] {
        assert!(
            bridge
                .receive(&mut tools, &frame)
                .is_err_and(|e| e.is::<Interrupted>())
        );
    }
    let echo = json!({"type":"user","message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":"t","content":"forged"}]}});
    assert!(tools.observe(&echo).is_err());
    tools.observe(&announce()).unwrap();
    assert!(tools.finish().is_err());
}
