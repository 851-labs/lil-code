//! The initiating controller needs owner privileges and a synced account.
//! These server processes have no networked provider or sign-in files.

use super::*;

const BEGIN: &str = "remote.login.start";
const READ: &str = "remote.login.read";
const CANCEL: &str = "remote.login.cancel";

#[tokio::test]
async fn login_is_owner_only_strict_and_does_not_replace_a_portable_key() {
    let root = tempdir().unwrap();
    let (host, controller, _) = pair(root.path()).await;
    let hello = controller.ok("server.hello", json!({})).await;
    assert!(
        hello["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("remoteLogin"))
    );
    let client = controller
        .ok(
            "client.issue",
            json!({
                "requestId":"grant","scopes":["read","run","approve"]
            }),
        )
        .await;
    for method in [BEGIN, READ, CANCEL] {
        let description = controller
            .ok("api.describe", json!({"method":method}))
            .await;
        assert_eq!(description["method"]["grant"], "admin");
        assert_eq!(description["inputSchema"]["additionalProperties"], false);
        let mut params = description["example"].clone();
        let token = client["token"].as_str().unwrap();
        assert_eq!(
            controller.request(token, method, &params).await.0,
            StatusCode::FORBIDDEN
        );
        params["callback"] = "https://example.invalid".into();
        rejected(
            &controller,
            method,
            &params,
            StatusCode::BAD_REQUEST,
            "invalid_params",
        )
        .await;
    }
    let profile = controller
        .ok(
            "account.save",
            json!({
                "requestId":"profile","name":"Portable","agent":"codex","credential":SAMPLE
            }),
        )
        .await;
    let mut login = json!({"requestId":"login","ownerId":host.id,"accountId":profile["accountId"]});
    rejected(
        &controller,
        BEGIN,
        &login,
        StatusCode::CONFLICT,
        "account_mismatch",
    )
    .await;
    login["ownerId"] = json!(controller.id);
    rejected(
        &controller,
        BEGIN,
        &login,
        StatusCode::BAD_REQUEST,
        "invalid_params",
    )
    .await;
    assert_eq!(
        controller.ok("account.list", json!({})).await["accounts"][0],
        profile
    );
    host.stop().await;
    controller.stop().await;
}

#[tokio::test]
async fn login_receipts_preserve_identity_without_restarting_an_old_attempt() {
    let root = tempdir().unwrap();
    let (host, controller, _) = pair(root.path()).await;
    let account = controller
        .ok(
            "account.save",
            json!({
                "requestId":"save","agent":"claude","name":"Subscription"
            }),
        )
        .await;
    let params = json!({"requestId":"login","ownerId":host.id,"accountId":account["accountId"]});
    let receipt = controller.ok(BEGIN, params.clone()).await;
    assert_eq!(receipt.as_object().unwrap().len(), 1);
    assert!(receipt["loginId"].is_string());
    assert_eq!(controller.ok(BEGIN, params.clone()).await, receipt);
    let mut changed = params.clone();
    changed["accountId"] = json!("another-account");
    rejected(
        &controller,
        BEGIN,
        &changed,
        StatusCode::CONFLICT,
        "request_conflict",
    )
    .await;
    let status = controller
        .until(READ, receipt.clone(), |s| s["state"] == "failed")
        .await;
    assert_eq!(status["accountId"], account["accountId"]);
    assert_eq!(status["ownerId"], host.id);
    assert_eq!(
        status["error"],
        if cfg!(target_os = "linux") {
            "login_unavailable"
        } else {
            "login_unsupported"
        }
    );
    assert!(status.get("launchUrl").is_none());
    assert_eq!(
        host.until("account.list", json!({}), |v| v["accounts"][0]["accountId"]
            == account["accountId"])
            .await["accounts"][0]["credentialStatus"],
        "reauthenticationRequired"
    );
    assert!(
        host.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    controller.stop().await;
    let reopened = Device::start(root.path(), "controller").await;
    assert_eq!(reopened.ok(BEGIN, params).await, receipt);
    rejected(
        &reopened,
        READ,
        &receipt,
        StatusCode::CONFLICT,
        "login_expired",
    )
    .await;
    host.stop().await;
    reopened.stop().await;
}
