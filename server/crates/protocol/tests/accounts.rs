#![forbid(unsafe_code)]

use lil_code_protocol::{Account, AccountAuth, SaveAccount, SetPreference};
use serde_json::{from_value, json, to_value};

#[test]
fn preference_reset_is_required_but_nullable() {
    let mut request = json!({"requestId":"r1", "key":"theme"});
    assert!(from_value::<SetPreference>(request.clone()).is_err());
    request["value"] = json!(null);
    let reset: SetPreference = from_value(request.clone()).unwrap();
    assert!(reset.value.is_none());
    assert_eq!(to_value(reset).unwrap(), request);

    let schema = schemars::schema_for!(SetPreference).to_value();
    assert!(
        schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "value")
    );
    assert!(
        schema["properties"]["value"]["type"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "null")
    );
}

#[test]
fn account_writes_accept_a_credential_but_public_profiles_only_expose_status() {
    let write: SaveAccount = from_value(json!({
        "requestId":"r1", "name":"Demo", "agent":"fake", "credential":"synthetic"
    }))
    .unwrap();
    assert_eq!(write.credential.as_deref(), Some("synthetic"));
    assert!(!write.clear_credential);

    let mut profile = json!({
        "accountId":"a1", "name":"Demo", "agent":"fake",
        "provider":"fake", "auth":"none", "credentialStatus":"apiKey"
    });
    let account: Account = from_value(profile.clone()).unwrap();
    assert_eq!(to_value(account).unwrap(), profile);
    profile["credential"] = json!("synthetic");
    assert!(from_value::<Account>(profile).is_err());
}

#[test]
fn authentication_method_is_explicit_on_reads_and_strict_when_supplied() {
    let mut input = json!({"requestId":"r","name":"Work","agent":"codex"});
    assert!(
        from_value::<SaveAccount>(input.clone())
            .unwrap()
            .auth
            .is_none()
    );
    let mut profile = json!({
        "accountId":"a","name":"Work","agent":"codex",
        "provider":"openai","credentialStatus":"reauthenticationRequired"
    });
    assert!(from_value::<Account>(profile.clone()).is_err());
    for auth in [AccountAuth::Subscription, AccountAuth::ApiKey] {
        let wire = to_value(auth).unwrap();
        input["auth"] = wire.clone();
        profile["auth"] = wire;
        assert_eq!(
            from_value::<SaveAccount>(input.clone()).unwrap().auth,
            Some(auth)
        );
        assert_eq!(from_value::<Account>(profile.clone()).unwrap().auth, auth);
    }
    for invalid in [
        json!(null),
        json!("unknown"),
        json!({"apiKey":null}),
        json!(false),
    ] {
        input["auth"] = invalid.clone();
        profile["auth"] = invalid;
        assert!(from_value::<SaveAccount>(input.clone()).is_err());
        assert!(from_value::<Account>(profile.clone()).is_err());
    }
}
