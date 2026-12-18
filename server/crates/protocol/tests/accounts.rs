#![forbid(unsafe_code)]

use lil_code_protocol::{Account, SaveAccount, SetPreference};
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
        "provider":"fake", "credentialStatus":"apiKey"
    });
    let account: Account = from_value(profile.clone()).unwrap();
    assert_eq!(to_value(account).unwrap(), profile);
    profile["credential"] = json!("synthetic");
    assert!(from_value::<Account>(profile).is_err());
}
