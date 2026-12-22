use super::{Chat, frames, send};
use serde_json::json;

pub(super) fn run(args: &[String]) {
    assert!(args[1] == "--strict-mcp-config");
    if args.last().unwrap() == "--version" {
        return println!("2.0.0-benchmark");
    }
    if args.last().unwrap() == "--help" {
        return println!("--model haiku");
    }
    if args.ends_with(&["auth".into(), "status".into(), "--json".into()]) {
        return send(json!({"loggedIn":true,"authMethod":"claude.ai"}));
    }
    for pair in [
        ["--tools", ""],
        ["--permission-mode", "dontAsk"],
        ["--input-format", "stream-json"],
    ] {
        assert!(args.windows(2).any(|a| a == pair));
    }
    let session = args
        .windows(2)
        .find(|a| a[0] == "--session-id")
        .map(|a| a[1].as_str());
    let mut chat = Chat::default();
    let mut held = false;
    for frame in frames() {
        assert!(!held && frame["type"] == "user" && frame["message"]["role"] == "user");
        assert!(frame["session_id"] == session.unwrap_or(""));
        let answer = chat.answer(&frame["message"]["content"]);
        let id = session.unwrap_or("bench");
        send(json!({"type":"system","subtype":"init","session_id":id,
            "permissionMode":"dontAsk","tools":[],"mcp_servers":[]}));
        send(json!({"type":"stream_event","session_id":id,"event":{
            "type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":answer.text}}}));
        if answer.hold {
            held = true;
            continue;
        }
        send(json!({"type":"assistant","session_id":id,"message":{
            "role":"assistant","content":[{"type":"text","text":answer.text}]}}));
        send(json!({"type":"result","session_id":id,"subtype":"success",
            "is_error":false,"result":answer.text,"stop_reason":"end_turn","permission_denials":[]}));
    }
    if held && session.is_none() {
        // The one-shot adapter closes stdin immediately. Wait for termination
        // after publishing the hold marker, even on that cold path.
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}
