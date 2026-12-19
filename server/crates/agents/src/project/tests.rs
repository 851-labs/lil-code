use super::*;
use crate::Event;

struct Unavailable;

impl Runtime for Unavailable {
    fn emit(&mut self, _: Event) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn only_declared_named_arguments_can_reach_an_explicit_executor() {
    let mut calls = Calls::default();
    for schema in definitions() {
        let name = schema["name"].as_str().unwrap();
        let keys = schema["inputSchema"]["required"].as_array().unwrap();
        let mut args = Value::Object(Default::default());
        for key in keys {
            args[key.as_str().unwrap()] = json!("value");
        }
        calls.announce(name, name, &args).unwrap();
        assert!(calls.announce(name, name, &args).is_err());
        let active = calls.start(&mut Unavailable, name, name, &args).unwrap();
        assert!(active.work.await.is_err());
        assert!(calls.start(&mut Unavailable, name, name, &args).is_err());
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
                "new",
                "read_file",
                &json!({"path":"second"})
            )
            .is_err()
    );
}
