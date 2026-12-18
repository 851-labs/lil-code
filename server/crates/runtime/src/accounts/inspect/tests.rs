use serde_json::json;

#[test]
fn only_a_single_bound_login_with_network_can_trigger_an_authenticated_probe() {
    use super::{Db, LoginCheck, Status, login_check};
    let temp = tempfile::tempdir().unwrap();
    let db = Db::open(&temp.path().join("profile"), "synthetic-probe-passphrase").unwrap();
    let id = crate::uid();
    let key = format!("credential:{id}");
    db.put(
        "account",
        &id,
        &json!({"accountId":id,"agent":"codex","name":"Sample"}),
    )
    .unwrap();
    let check = |network| login_check(&db, "codex", Some(&id), network).unwrap();

    assert!(matches!(
        check(true),
        LoginCheck::Skip(Status::ReauthenticationRequired)
    ));
    db.remember("nativeLogin", "codex", &id).unwrap();
    assert!(matches!(
        check(false),
        LoginCheck::Skip(Status::NetworkDisabled)
    ));
    assert!(matches!(check(true), LoginCheck::Codex { profile } if profile == db.profile()));

    // A replicated key can arrive after the owner binds a local login.
    db.put(
        "account",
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
    db.put(
        "account",
        &key,
        &json!({"agent":"opencode","credential":"test-only"}),
    )
    .unwrap();
    assert!(matches!(
        login_check(&db,"codex",Some(&id), true),
        Err(e) if e.code == "account_mismatch" && e.message == "Account belongs to another agent"
    ));
}
