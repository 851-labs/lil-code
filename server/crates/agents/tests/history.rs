//! Public history helpers work without a running provider or a sandbox.
use lil_code_agents::{Provider, claude_prompt};
use lil_code_protocol::{FileChange, Item, Patch, Status, Turn};
use serde_json::{Value, json};
use std::sync::Arc;
use zeroize::Zeroizing;

#[test]
fn only_whole_completed_turns_are_replayed_in_order() {
    let turns = [
        (1, Status::Completed),
        (2, Status::Completed),
        (3, Status::Cancelled),
        (4, Status::Completed),
    ]
    .map(|(number, status)| Turn {
        thread_id: "thread".into(),
        owner_id: "local".into(),
        turn_id: number.to_string(),
        number,
        status,
        access: lil_code_protocol::Access::None,
        error: None,
    });
    let oversized = "a".repeat(192_000);
    let items = [
        (1, 1, "user", oversized.as_str()),
        (2, 1, "user", "hello"),
        (2, 2, "assistant", "world"),
        (3, 1, "user", "cancelled private"),
        (4, 1, "tool", "tool private"),
        (4, 2, "user", "more"),
        (4, 3, "assistant", "answer"),
    ]
    .map(|(turn, position, role, text)| Item {
        thread_id: "thread".into(),
        owner_id: "local".into(),
        turn_id: turn.to_string(),
        item_id: format!("{turn}-{position}"),
        position,
        role: role.into(),
        text: text.into(),
        attachments: vec![],
    });
    let body = claude_prompt("next", &turns, &items, false).unwrap();
    let history: Value = serde_json::from_str(body.lines().nth(1).unwrap()).unwrap();
    assert_eq!(
        history,
        json!({"truncated":true,"turns":[
            [{"role":"user","text":"hello"},{"role":"assistant","text":"world"}],
            [{"role":"user","text":"more"},{"role":"assistant","text":"answer"}]
        ]})
    );
    assert!(body.ends_with("Current request:\nnext"));
    assert_eq!(claude_prompt("plain", &[], &[], false).unwrap(), "plain");
}

#[test]
fn saved_review_with_credential_in_path_or_text_is_unavailable() {
    let marker = "local-test-marker";
    let key = Arc::new(Zeroizing::new(marker.to_owned()));
    for provider in [Provider::CodexKey(key.clone()), Provider::OpenCode(key)] {
        for (path, body, preexisting) in [
            (marker, "text", "old"),
            ("file", marker, "old"),
            ("file", "text", marker),
            ("file", "text", "old"),
        ] {
            let mut patch = Patch {
                thread_id: "thread".into(),
                turn_id: "turn".into(),
                owner_id: "local".into(),
                available: true,
                omitted: false,
                preexisting: vec![preexisting.into()],
                files: vec![FileChange {
                    path: path.into(),
                    status: "modified".into(),
                    patch: body.into(),
                    truncated: false,
                }],
            };
            let before = serde_json::to_string(&patch).unwrap();
            provider.protect_patch(&mut patch);
            if before.contains(marker) {
                assert!(!patch.available);
                assert!(patch.files.is_empty() && patch.preexisting.is_empty());
                assert!(!serde_json::to_string(&patch).unwrap().contains(marker));
            } else {
                assert_eq!(serde_json::to_string(&patch).unwrap(), before);
            }
        }
    }
}
