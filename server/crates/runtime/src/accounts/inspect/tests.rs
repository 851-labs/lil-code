use crate::db::fixtures;
use miso_store::kinds;
use serde_json::json;

#[test]
fn only_a_single_bound_login_with_network_can_trigger_an_authenticated_probe() {
    use super::{Db, LoginCheck, Status, login_check};
    let temp = tempfile::tempdir().unwrap();
    let db = Db::open(&temp.path().join("profile"), "synthetic-probe-passphrase").unwrap();
    let id = crate::uid();
    let key = format!("credential:{id}");
    db.write(
        fixtures::ACCOUNT,
        &id,
        &json!({"accountId":id,"agent":"codex","auth":"subscription","name":"Sample"}),
    )
    .unwrap();
    let check = |network| login_check(&db, "codex", Some(&id), network).unwrap();

    assert!(matches!(
        check(true),
        LoginCheck::Skip(Status::ReauthenticationRequired)
    ));
    db.write_local(kinds::NATIVE_LOGIN, "codex", &id).unwrap();
    assert!(matches!(
        check(false),
        LoginCheck::Skip(Status::NetworkDisabled)
    ));
    assert!(matches!(check(true), LoginCheck::Codex { profile } if profile == db.profile()));
    super::verify_result(&db, "codex", Some(&id)).unwrap();
    db.remove_local(kinds::NATIVE_LOGIN, "codex").unwrap();
    assert_eq!(
        super::verify_result(&db, "codex", Some(&id))
            .unwrap_err()
            .code,
        "reauth_required"
    );
    db.write_local(kinds::NATIVE_LOGIN, "codex", &id).unwrap();

    // A conflicting record must never allow a provider probe or a fallback.
    db.write(
        fixtures::ACCOUNT,
        &key,
        &json!({"agent":"codex","credential":"test-only"}),
    )
    .unwrap();
    for network in [false, true] {
        assert!(matches!(
            check(network),
            LoginCheck::Skip(Status::CredentialConflict)
        ));
    }
    assert!(super::verify_result(&db, "codex", Some(&id)).is_err());
    db.write(
        fixtures::ACCOUNT,
        &key,
        &json!({"agent":"opencode","credential":"test-only"}),
    )
    .unwrap();
    assert!(matches!(
        login_check(&db,"codex",Some(&id), true),
        Err(e) if e.code == "account_mismatch"
    ));

    for agent in ["gemini", "antigravity"] {
        let id = crate::uid();
        db.write(
            fixtures::ACCOUNT,
            &id,
            &json!({"accountId":id,"agent":agent,"auth":"apiKey","name":"Fixture"}),
        )
        .unwrap();
        db.write(
            fixtures::ACCOUNT,
            &format!("credential:{id}"),
            &json!({"agent":agent,"credential":"test-only"}),
        )
        .unwrap();
        assert!(matches!(
            login_check(&db, agent, Some(&id), true),
            Ok(LoginCheck::Skip(Status::KeyConfigured))
        ));
    }
}
