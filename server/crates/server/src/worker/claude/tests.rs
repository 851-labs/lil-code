mod failures;

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use lil_code_protocol::{Item, Status, Turn};
use serde_json::{Value, json};
use tokio::time::timeout;

use super::{
    launch::{Scratch, execute},
    status_command,
    stream::Reply,
    with_history,
};
#[cfg(target_os = "macos")]
use crate::sandbox;

fn script_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/claude.mjs")
        .canonicalize()
        .expect("missing scripted Claude fixture")
}

fn fixture() -> Option<PathBuf> {
    scripted_peer_available().then(script_path)
}

pub(super) fn scripted_peer_available() -> bool {
    let platform = (cfg!(target_os = "macos") && Path::new("/usr/bin/sandbox-exec").is_file())
        || (cfg!(target_os = "linux")
            && ["/usr/bin/bwrap", "/bin/bwrap"]
                .iter()
                .any(|p| Path::new(p).is_file()));
    if !platform
        || !["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]
            .iter()
            .any(|p| Path::new(p).is_file())
    {
        eprintln!("Skipping scripted Claude peer. Requires Node and sandbox-exec or Bubblewrap.");
        return false;
    }
    true
}

fn turn(number: u64, status: Status) -> Turn {
    Turn {
        thread_id: "thread".into(),
        owner_id: "local".into(),
        turn_id: number.to_string(),
        number,
        status,
        error: None,
    }
}
fn message(turn: u64, role: &str, text: &str) -> Item {
    Item {
        thread_id: "thread".into(),
        owner_id: "local".into(),
        turn_id: turn.to_string(),
        item_id: "item".into(),
        position: 1,
        role: role.into(),
        text: text.into(),
        attachments: vec![],
    }
}

#[test]
fn replay_cursors_count_only_completed_turns_between_the_branch_and_the_head() {
    let tmp = tempfile::tempdir().unwrap();
    let db = crate::db::Db::open(&tmp.path().join("profile"), "scripted history").unwrap();
    let thread = serde_json::from_value(json!({
        "threadId":"thread","projectId":"project","ownerId":db.id(),"agent":"claude",
        "title":"test","location":{"kind":"local"},"access":"read",
        "turnId":"7","status":"running","updatedAt":0
    }))
    .unwrap();
    for number in 1..=7 {
        let status = match number {
            3 => Status::Failed,
            5 => Status::Interrupted,
            6 => Status::Cancelled,
            _ => Status::Completed,
        };
        let mut entry = turn(number, status);
        entry.owner_id = db.id();
        db.put("turn", &entry.turn_id, &entry).unwrap();
    }

    let latest = db.completed_history(&thread, 1, 7, 1).unwrap();
    assert_eq!(latest.turns[0].number, 4);
    assert_eq!(latest.before, Some(4));
    let older = db
        .completed_history(&thread, 1, latest.before.unwrap(), 1)
        .unwrap();
    assert_eq!(older.turns[0].number, 2);
    assert_eq!(older.before, None);
    // The client still sees every attempt in its ordinary history.
    assert_eq!(db.page(&thread, None, 7).unwrap().turns.len(), 7);
}

#[test]
fn only_whole_completed_turns_are_replayed_in_order() {
    let turns = vec![
        turn(1, Status::Completed),
        turn(2, Status::Completed),
        turn(3, Status::Cancelled),
        turn(4, Status::Completed),
    ];
    let items = vec![
        message(1, "user", &"a".repeat(96000 * 2)),
        message(2, "user", "hello"),
        message(2, "assistant", "world"),
        message(3, "user", "cancelled private"),
        message(4, "tool", "tool private"),
        message(4, "user", "more"),
        message(4, "assistant", "answer"),
    ];
    let body = with_history("next", &turns, &items, false).unwrap();
    let history: Value = serde_json::from_str(body.lines().nth(1).unwrap()).unwrap();
    assert_eq!(
        history,
        json!({"truncated":true,"turns":[
            [{"role":"user","text":"hello"},{"role":"assistant","text":"world"}],
            [{"role":"user","text":"more"},{"role":"assistant","text":"answer"}]
        ]})
    );
    assert!(body.ends_with("Current request:\nnext"));
    assert_eq!(with_history("plain", &[], &[], false).unwrap(), "plain");
}

fn active_reply() -> Reply {
    let mut reply = Reply::default();
    let init = json!({
        "type": "system", "subtype": "init", "session_id": "active",
        "tools": [], "mcp_servers": [], "permissionMode": "dontAsk"
    });
    assert!(!reply.handle(&init, &mut never_emit).unwrap());
    reply
}

fn never_emit(_: String) -> anyhow::Result<()> {
    panic!("Unexpected Claude output")
}

#[test]
fn reject_wrong_session_tools_and_incomplete_answers() {
    for frame in [
        json!({"type":"assistant","session_id":"other","message":{"content":[{"type":"text","text":"wrong"}]}}),
        json!({"type":"assistant","session_id":"active","parent_tool_use_id":"private","message":{"content":[]}}),
        json!({"type":"stream_event","session_id":"active","event":{"type":"content_block_start","content_block":{"type":"tool_use"}}}),
        json!({"type":"result","session_id":"active","subtype":"success","is_error":false,"result":"incomplete","stop_reason":"max_tokens"}),
        json!({"type":"result","session_id":"active","subtype":"success","is_error":true,"result":"provider error"}),
        json!({"type":"result","session_id":"active","subtype":"success","is_error":false,"api_error_status":429,"result":"provider error"}),
        json!({"type":"system","subtype":"permission_denied","session_id":"active"}),
    ] {
        assert!(active_reply().handle(&frame, &mut never_emit).is_err());
    }
}

#[test]
fn conflicting_replay_and_mixed_tool_blocks_emit_no_extra_text() {
    let mut reply = active_reply();
    let mut chunks = Vec::new();
    let mut emit = |chunk| {
        chunks.push(chunk);
        Ok(())
    };
    let delta = json!({
        "type": "stream_event", "session_id": "active",
        "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "first"}}
    });
    assert!(!reply.handle(&delta, &mut emit).unwrap());
    for blocks in [
        json!([{"type": "text", "text": "replacement"}]),
        json!([{"type": "text", "text": "first and more"}, {"type": "tool_use"}]),
    ] {
        let frame = json!({
            "type": "assistant", "session_id": "active", "message": {"content": blocks}
        });
        assert!(reply.handle(&frame, &mut emit).is_err());
    }
    assert_eq!(chunks, ["first"]);
}

#[tokio::test]
async fn private_cli_stream_and_follow_up() {
    let Some(script) = fixture() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let previous = with_history(
        "next",
        &[turn(1, Status::Completed)],
        &[
            message(1, "user", "old"),
            message(1, "assistant", "Hello 🚀!"),
        ],
        false,
    )
    .unwrap();
    for (prompt, expected) in [("hello", "Hello 🚀!"), (previous.as_str(), "continued")] {
        let scratch = Scratch::new(tmp.path()).unwrap();
        fs::write(scratch.path().join("outside.txt"), "not visible").unwrap();
        let mut chunks = vec![];
        execute(
            &script,
            &scratch,
            false,
            Some("haiku"),
            Some(lil_code_protocol::ReasoningEffort::Low),
            prompt,
            |chunk| {
                chunks.push(chunk);
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks.concat(), expected);
        drop(scratch);
        assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
    }
}

#[test]
fn rejects_reused_state_and_checkout_access() {
    let tmp = tempfile::tempdir().unwrap();
    let scratch = Scratch::new(tmp.path()).unwrap();
    let home = scratch.path().join("home");
    let cwd = scratch.path().join("empty");
    let script = script_path();
    fs::write(cwd.join("project-file"), "data").unwrap();
    assert!(status_command(&script, &home, &cwd, false).is_err());
    fs::remove_file(cwd.join("project-file")).unwrap();
    fs::write(home.join("settings"), "data").unwrap();
    assert!(status_command(&script, &home, &cwd, false).is_err());
}

#[test]
fn a_binary_alone_cannot_enable_file_backed_native_login() {
    let script = script_path();
    let providers = crate::Providers {
        claude: Some(script.clone()),
        network: true,
        ..Default::default()
    };
    assert_eq!(providers.available("claude"), cfg!(target_os = "macos"));
    if !cfg!(target_os = "macos") {
        let tmp = tempfile::tempdir().unwrap();
        let scratch = Scratch::new(tmp.path()).unwrap();
        let home = scratch.path().join("home");
        let cwd = scratch.path().join("empty");
        let error = status_command(&script, &home, &cwd, true).unwrap_err();
        assert_eq!(error.to_string(), "sandbox_unavailable");
        assert_eq!(home.read_dir().unwrap().count(), 0);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn keychain_policy_only_for_opted_in_native_launcher() {
    use sandbox::{Checkout, ClaudeLogin, Launch, Network};
    let tmp = tempfile::tempdir().unwrap();
    let script = script_path();
    for launch in [
        Launch::Claude(ClaudeLogin::Offline),
        Launch::Claude(ClaudeLogin::Keychain),
        Launch::Codex {
            checkout: Checkout::ReadOnly,
            network: Network::Enabled,
        },
        Launch::OpenCode {
            checkout: Checkout::ReadOnly,
            network: Network::Enabled,
        },
    ] {
        let scratch = Scratch::new(tmp.path()).unwrap();
        let cmd = sandbox::command(
            &script,
            launch,
            &scratch.path().join("empty"),
            &scratch.path().join("home"),
        );
        if launch == Launch::Claude(ClaudeLogin::Keychain) {
            let error = cmd.unwrap_err();
            assert!(error.to_string().contains("signed native Claude"));
            continue;
        }
        let cmd = cmd.unwrap();
        let args: Vec<_> = cmd.as_std().get_args().collect();
        let policy = args.windows(2).find(|w| w[0] == "-p").unwrap()[1]
            .to_str()
            .unwrap();
        assert!(!policy.contains("securityd.xpc"));
        assert!(!policy.contains("/usr/bin/security"));
        assert!(!policy.contains("Library/Keychains"));
    }
}

#[tokio::test]
async fn closed_on_sign_out_rejected_auth_tools_malformed_model_and_crash() {
    let Some(script) = fixture() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let signed_out = tmp.path().join("signed-out.mjs");
    fs::copy(&script, &signed_out).unwrap();
    let key_only = tmp.path().join("api-key.mjs");
    fs::copy(&script, &key_only).unwrap();
    for (path, prompt, model, expected) in [
        (&signed_out, "hello", "haiku", "reauth_required"),
        (&key_only, "hello", "haiku", "reauth_required"),
        (&script, "expired", "haiku", "reauth_required"),
        (&script, "tools", "haiku", "sandbox_unavailable"),
        (&script, "request", "haiku", "Unexpected Claude event"),
        (&script, "crash", "haiku", "Invalid Claude response"),
        (&script, "hello", "--plugin-dir", "model_unavailable"),
    ] {
        let scratch = Scratch::new(tmp.path()).unwrap();
        let error = execute(path, &scratch, false, Some(model), None, prompt, |_| {
            panic!("unexpected output")
        })
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), expected);
    }
}

#[tokio::test]
async fn cancellation_drops_worker_while_waiting_for_more_output() {
    let Some(script) = fixture() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let signal = tokio::sync::Notify::new();
    let mut chunks = Vec::new();
    let scratch = Scratch::new(tmp.path()).unwrap();
    tokio::select! {
        result = execute(&script,&scratch,false,Some("haiku"),None,"wait",|chunk| {
            chunks.push(chunk);signal.notify_one();Ok(())
        }) => panic!("premature exit {result:?}"),
        _ = timeout(Duration::from_secs(10), signal.notified()) => {}
    }
    assert_eq!(chunks, ["visible before cancel"]);
    drop(scratch);
    assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
}
