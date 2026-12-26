//! Public history helpers work without a running provider or a sandbox.
use miso_agents::{Provider, claude_prompt};
use miso_protocol::{Entry, FileChange, Patch, Status, Turn};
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
        started_at: 1,
        finished_at: Some(2),
        status,
        access: miso_protocol::Access::None,
        error: None,
    });
    let oversized = "a".repeat(192_000);
    let entries = [
        (1, 1, "user", oversized.as_str()),
        (2, 1, "user", "hello"),
        (2, 2, "assistant", "world"),
        (3, 1, "user", "cancelled private"),
        (4, 1, "tool", "tool private"),
        (4, 2, "user", "more"),
        (4, 3, "assistant", "answer"),
    ]
    .map(|(turn, position, role, text)| Entry {
        thread_id: "thread".into(),
        owner_id: "local".into(),
        turn_id: turn.to_string(),
        entry_id: format!("{turn}-{position}"),
        position,
        kind: if role == "tool" {
            miso_protocol::EntryContent::Tool {
                state: miso_protocol::ToolState::Completed,
                call: miso_protocol::ToolCall::Other,
                output: Some(text.into()),
            }
        } else {
            miso_protocol::EntryContent::Message(miso_protocol::Message {
                role: if role == "user" {
                    miso_protocol::Role::User
                } else {
                    miso_protocol::Role::Assistant
                },
                phase: None,
                text: text.into(),
                attachments: vec![],
            })
        },
    });
    let mut entries = entries.to_vec();
    for kind in [
        miso_protocol::EntryContent::Plan {
            explanation: Some("private plan".into()),
            steps: vec![],
        },
        miso_protocol::EntryContent::Compaction {
            state: miso_protocol::CompactionState::Completed,
        },
        miso_protocol::EntryContent::Question {
            state: miso_protocol::QuestionState::Dismissed,
            fields: vec![miso_protocol::QuestionField {
                field_id: "1".into(),
                header: "header".into(),
                question: "private question".into(),
                options: vec![],
                allow_text: true,
            }],
            answers: vec![],
        },
    ] {
        let mut extra = entries.last().unwrap().clone();
        extra.position += 1;
        extra.entry_id = format!("4-{}", extra.position);
        extra.kind = kind;
        entries.push(extra);
    }
    let body = claude_prompt("next", &turns, &entries, false).unwrap();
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
