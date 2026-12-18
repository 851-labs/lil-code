//! Distinguish terminal provider errors from normal progress and partial frames.
use super::{Reply, Scratch, active_reply, execute, fixture, never_emit};
use serde_json::{Value, json};
use std::fs;

fn frame_failure(reply: &mut Reply, frame: &Value) -> String {
    reply
        .handle(frame, &mut never_emit)
        .unwrap_err()
        .to_string()
}

#[test]
fn assistant_and_result_errors_are_scoped_and_never_emitted_as_text() {
    let assistant = |code: &str| {
        json!({
            "type":"assistant","session_id":"active","error":code,
            "message":{"content":[{"type":"text","text":"private diagnostic"}]}
        })
    };
    let result = |code: u16| {
        json!({
            "type":"result","session_id":"active","subtype":"success","is_error":true,
            "result":"private diagnostic","api_error_status":code
        })
    };
    for (frame, expected) in [
        (assistant("authentication_failed"), "reauth_required"),
        (assistant("rate_limit"), "rate_limited"),
        (assistant("billing_error"), "Claude request failed"),
        (result(401), "reauth_required"),
        (result(402), "Incomplete Claude result"),
        (result(408), "timeout"),
        (result(429), "rate_limited"),
        (result(500), "Incomplete Claude result"),
        (result(504), "timeout"),
    ] {
        let wrong_session = "Unexpected Claude session";
        assert_eq!(frame_failure(&mut Reply::default(), &frame), wrong_session);
        let mut reply = active_reply();
        for (key, value) in [
            ("session_id", "other"),
            ("parent_tool_use_id", "tool"),
            ("agent_id", "child"),
        ] {
            let mut foreign = frame.clone();
            foreign[key] = json!(value);
            assert_eq!(frame_failure(&mut reply, &foreign), wrong_session);
        }
        assert_eq!(frame_failure(&mut reply, &frame), expected);
    }

    let mut reply = active_reply();
    reply
        .handle(&assistant("server_error"), &mut never_emit)
        .unwrap();
    assert_eq!(frame_failure(&mut reply, &result(504)), "timeout");
}

#[test]
fn rate_metadata_only_refines_a_terminal_rate_limit() {
    let rate = json!({"type":"assistant","session_id":"active","error":"rate_limit"});
    let update = |status: &str, window: &str| {
        json!({
            "type":"rate_limit_event","session_id":"active",
            "rate_limit_info":{"status":status,"rateLimitType":window}
        })
    };
    for (status, window, expected) in [
        ("rejected", "five_hour", "usage_limit"),
        ("rejected", "seven_day_opus", "usage_limit"),
        ("rejected", "overage", "usage_limit"),
        ("allowed_warning", "seven_day", "rate_limited"),
        ("allowed", "seven_day", "rate_limited"),
        ("rejected", "unrecognized", "rate_limited"),
    ] {
        let mut reply = active_reply();
        reply
            .handle(&update("rejected", "seven_day"), &mut never_emit)
            .unwrap();
        assert!(
            !reply
                .handle(&update(status, window), &mut never_emit)
                .unwrap()
        );
        assert_eq!(frame_failure(&mut reply, &rate), expected);
    }
    let mut reply = active_reply();
    let mut foreign = update("rejected", "five_hour");
    foreign["session_id"] = json!("other");
    assert!(reply.handle(&foreign, &mut never_emit).is_err());
    assert_eq!(frame_failure(&mut reply, &rate), "rate_limited");
    let mut reply = active_reply();
    reply
        .handle(&update("rejected", "five_hour"), &mut never_emit)
        .unwrap();
    let success = json!({"type":"result","session_id":"active","subtype":"success","is_error":false,"result":"answer"});
    assert!(
        reply
            .handle(&success, &mut |text| {
                assert_eq!(text, "answer");
                Ok(())
            })
            .unwrap()
    );
}

#[test]
fn provider_text_and_retry_notices_cannot_classify_a_failure() {
    let mut reply = active_reply();
    let retry = json!({"type":"system","subtype":"api_retry","session_id":"active","error":"authentication_failed","error_status":401});
    assert!(!reply.handle(&retry, &mut never_emit).unwrap());
    let failed = json!({
        "type":"result","session_id":"active","subtype":"success","is_error":true,
        "result":"authentication_failed 401 timeout 504 rate_limit 429 usage_limit"
    });
    assert_eq!(
        frame_failure(&mut reply, &failed),
        "Incomplete Claude result"
    );
}

#[tokio::test]
async fn eof_after_visible_text_is_distinct_from_invalid_or_oversized_frames() {
    let Some(script) = fixture() else { return };
    let tmp = tempfile::tempdir().unwrap();
    for prompt in [
        "broken-eof",
        "broken-malformed",
        "broken-truncated",
        "broken-oversized",
    ] {
        let scratch = Scratch::new(tmp.path()).unwrap();
        let mut chunks = Vec::new();
        let error = execute(
            &script,
            &scratch,
            false,
            Some("haiku"),
            None,
            prompt,
            |chunk| {
                chunks.push(chunk);
                Ok(())
            },
        )
        .await
        .unwrap_err();
        assert_eq!(chunks, ["visible before failure"]);
        assert_eq!(
            error.is::<crate::worker::Interrupted>(),
            matches!(prompt, "broken-eof" | "broken-truncated"),
            "{prompt}: {error}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_stalled_sign_in_check_is_a_timeout() {
    let Some(script) = fixture() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let stalled = tmp.path().join("stalled-status.mjs");
    fs::copy(&script, &stalled).unwrap();
    let scratch = Scratch::new(tmp.path()).unwrap();
    let err = execute(
        &stalled,
        &scratch,
        false,
        Some("haiku"),
        None,
        "hello",
        never_emit,
    )
    .await
    .unwrap_err();
    assert_eq!(err.to_string(), "timeout");
}

#[tokio::test]
async fn a_provider_that_never_exits_keeps_the_reply_and_times_out() {
    let Some(script) = fixture() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let scratch = Scratch::new(tmp.path()).unwrap();
    let mut text = String::new();
    let err = execute(
        &script,
        &scratch,
        false,
        Some("haiku"),
        None,
        "stalled-exit",
        |chunk| {
            // Sign-in must finish normally. Advance virtual time only during
            // the prompt process, which emits a full result but never exits.
            if text.is_empty() {
                tokio::time::pause();
            }
            text.push_str(&chunk);
            Ok(())
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.to_string(), "timeout");
    assert_eq!(text, "Hello 🚀!");
}
