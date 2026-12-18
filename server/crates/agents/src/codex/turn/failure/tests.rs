use super::{classify, outcome, reported};
use serde_json::{Value, json};

#[test]
fn only_supported_structured_failures_receive_a_specific_status() {
    for info in [
        "usageLimitExceeded",
        "sessionBudgetExceeded",
        "apiKeySpendLimitExceeded",
        "projectSpendLimitExceeded",
        "organizationSpendLimitExceeded",
        "gatewaySpendLimitExceeded",
    ] {
        assert_eq!(classify(&json!(info)), Some("usage_limit"));
    }
    assert_eq!(classify(&json!("modelNotFound")), Some("model_unavailable"));
    for (kind, status, expected) in [
        ("httpConnectionFailed", 401, "reauth_required"),
        ("responseStreamConnectionFailed", 408, "timeout"),
        ("responseTooManyFailedAttempts", 429, "rate_limited"),
        ("responseStreamDisconnected", 504, "timeout"),
    ] {
        let info = json!({(kind): {"httpStatusCode": status}});
        assert_eq!(classify(&info), Some(expected));
    }
    for info in [
        Value::Null,
        json!("unknown"),
        json!("reauth_required"),
        json!("unauthorized HTTP 429"),
        json!({"bogus":{"httpStatusCode":429}}),
        json!({"httpConnectionFailed":{"httpStatusCode":"429"}}),
        json!({"httpConnectionFailed":{"httpStatusCode":429}, "extra":true}),
    ] {
        assert_eq!(classify(&info), None, "{info}");
    }
}

#[test]
fn transient_failures_do_not_override_the_matching_terminal_turn() {
    let mut event = json!({"error": {"codexErrorInfo": "unauthorized"}});
    assert!(reported(&event).is_none());
    event["willRetry"] = json!(true);
    assert!(reported(&event).is_none());
    event["willRetry"] = json!(false);
    let previous = reported(&event);
    assert_eq!(previous, Some("reauth_required"));
    assert!(outcome(&json!({"status":"completed"}), previous).is_ok());
    let failed = json!({"status":"failed","error":{"codexErrorInfo":"other"}});
    assert_eq!(
        outcome(&failed, previous).unwrap_err().to_string(),
        "worker_failed"
    );
}
