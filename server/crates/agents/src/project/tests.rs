use super::*;
use crate::Event;

struct Unavailable;

#[test]
fn declarations_and_dispatch_agree_for_every_permission() {
    let all = definitions(Access::Edit);
    for (access, expected) in [(Access::None, 0), (Access::Read, 3), (Access::Edit, 6)] {
        let exposed = definitions(access);
        assert_eq!(exposed.len(), expected);
        for schema in &all {
            let name = schema["name"].as_str().unwrap();
            let mut args = json!({});
            for key in schema["inputSchema"]["required"].as_array().unwrap() {
                args[key.as_str().unwrap()] = json!("value");
            }
            let mut calls = Calls::new(access);
            let allowed = exposed.contains(schema);
            assert_eq!(calls.announce(name, name, &args).is_ok(), allowed, "{name}");
            assert_eq!(calls.take(name, name, &args).is_ok(), allowed, "{name}");
        }
    }
}

#[test]
fn credentials_are_checked_after_decoding() {
    let key = Provider::CodexKey(std::sync::Arc::new(zeroize::Zeroizing::new(
        "sample-key".into(),
    )));
    let json: Value = serde_json::from_str(r#"{"args":[{"text":"sample\u002dkey"}]}"#).unwrap();
    assert!(key.contains_credential_in(&json));
    assert!(!Provider::CodexProject.contains_credential_in(&json));
    for schema in definitions(Access::Edit) {
        let name = schema["name"].as_str().unwrap();
        let required = schema["inputSchema"]["required"].as_array().unwrap();
        let mut args = json!({});
        for key in required {
            args[key.as_str().unwrap()] = json!("safe");
        }
        for field in required {
            let field = field.as_str().unwrap();
            args[field] = json!("sample-key");
            let operation = parse(name, &args).unwrap();
            assert!(operation.contains_credential(&key), "{name} {field}");
            args[field] = json!("safe");
        }
    }
}

impl Runtime for Unavailable {
    fn emit(&mut self, _: Event) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn only_declared_named_arguments_can_reach_an_explicit_executor() {
    let mut calls = Calls::new(Access::Edit);
    for schema in definitions(Access::Edit) {
        let name = schema["name"].as_str().unwrap();
        let keys = schema["inputSchema"]["required"].as_array().unwrap();
        let mut args = Value::Object(Default::default());
        for key in keys {
            args[key.as_str().unwrap()] = json!("value");
        }
        calls.announce(name, name, &args).unwrap();
        assert!(calls.announce(name, name, &args).is_err());
        let active = calls
            .start(
                &mut Unavailable,
                &Provider::CodexProject,
                &mut MetadataGuard::default(),
                name,
                name,
                &args,
            )
            .unwrap();
        assert!(active.work.await.is_err());
        assert!(
            calls
                .start(
                    &mut Unavailable,
                    &Provider::CodexProject,
                    &mut MetadataGuard::default(),
                    name,
                    name,
                    &args
                )
                .is_err()
        );
        assert!(parse(name, &json!(["args"])).is_err());
        assert!(parse(name, &json!({})).is_err());
        args["cwd"] = json!("another");
        assert!(parse(name, &args).is_err());
    }
    calls.finish().unwrap();
    assert!(parse("shell", &json!({"command":"test"})).is_err());
    calls
        .announce("new", "read_file", &json!({"path":"first"}))
        .unwrap();
    assert!(calls.finish().is_err());
    assert!(
        calls
            .start(
                &mut Unavailable,
                &Provider::CodexProject,
                &mut MetadataGuard::default(),
                "new",
                "read_file",
                &json!({"path":"second"})
            )
            .is_err()
    );
}
