use super::permissions::action;
use serde_json::{Value, json};

#[test]
fn one_concrete_command_with_unambiguous_once_and_reject_ids() {
    let cwd = std::env::current_dir().unwrap();
    let request = json!({
        "toolCall":{"name":"shell","title":"Build","kind":"execute","toolCallId":"build-1","status":"pending",
            "locations":[{"path":cwd}], "rawInput":{"command":"make test","cwd":cwd}},
        "options":[
            {"kind":"allow_once","optionId":"once"},
            {"kind":"reject_once","optionId":"reject"},
            {"kind":"allow_always","optionId":"always"}
        ]
    });
    assert_eq!(
        action(&request, &cwd).unwrap()["rawInput"]["command"],
        "make test"
    );
    let mut duplicate = request.clone();
    duplicate["toolCall"]["rawInput"]["workdir"] = json!(cwd);
    assert!(action(&duplicate, &cwd).is_none());
    let mut alternate = request.clone();
    alternate["toolCall"]["rawInput"]["cmd"] = json!("another command");
    assert!(action(&alternate, &cwd).is_none());
    for (path, value) in [
        ("/toolCall/rawInput", json!({})),
        ("/toolCall/status", json!("completed")),
        ("/toolCall/locations/0/path", json!(cwd.join("../other"))),
        ("/toolCall/rawInput/command", json!(" ")),
        ("/toolCall/rawInput/cwd", json!("/")),
        ("/toolCall/name", json!("untrusted")),
        ("/toolCall/kind", json!("other")),
        ("/toolCall/toolCallId", json!("")),
        ("/options/0/optionId", json!("always")),
        ("/options/1/optionId", json!("once")),
        ("/options/2", json!({"kind":"allow_once","optionId":"once"})),
        (
            "/options",
            json!([{"kind":"allow_always","optionId":"always"}]),
        ),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(action(&bad, &cwd).is_none(), "{path}");
    }
}

#[test]
fn approvals_require_complete_matching_file_diffs() {
    let cwd = std::env::current_dir().unwrap();
    let path = cwd.join("sample.md");
    let mut request = json!({
        "toolCall":{"title":"sample.md","name":"write","kind":"edit","toolCallId":"file-1","status":"pending",
            "locations":[{"path":path}], "rawInput":{"path":"sample.md","content":"Hello"},
            "content":[{"path":path,"type":"diff","oldText":null,"newText":"Hello"}]},
        "options":[
            {"kind":"allow_once","optionId":"once"},
            {"kind":"reject_once","optionId":"reject"}
        ]
    });
    let approval = action(&request, &cwd).unwrap();
    assert_eq!(approval["kind"], "fileChange");
    assert_eq!(approval["changes"], request["toolCall"]["content"]);
    for (path, value) in [
        ("/toolCall/rawInput/path", json!("elsewhere")),
        ("/toolCall/rawInput/content", json!("different")),
        ("/toolCall/content/0/oldText", json!(false)),
        ("/toolCall/content/0/path", json!("/outside")),
        ("/toolCall/content", json!([])),
        ("/toolCall/title", json!("x".repeat(65536))),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(action(&bad, &cwd).is_none(), "{path}");
    }
    request["toolCall"]["_meta"] = json!({"opencode/child-session":{"id":"child"}});
    assert!(action(&request, &cwd).is_none());
}

#[test]
fn edit_must_reproduce_the_entire_preview_at_one_explicit_path() {
    let cwd = std::env::current_dir().unwrap();
    let path = cwd.join("sample.md");
    let request = json!({
        "toolCall":{"title":"sample.md","name":"edit","kind":"edit","toolCallId":"edit-1","status":"pending",
            "locations":[{"path":path}],
            "rawInput":{"path":"sample.md","oldString":"one","newString":"two"},
            "content":[{"path":path,"type":"diff","oldText":"one line","newText":"two line"}]},
        "options":[
            {"kind":"allow_once","optionId":"once"},
            {"kind":"reject_once","optionId":"reject"}
        ]
    });
    assert!(action(&request, &cwd).is_some());
    for (field, value) in [
        ("/toolCall/rawInput/path", json!("another.md")),
        ("/toolCall/rawInput/oldString", json!("missing")),
        ("/toolCall/rawInput/newString", json!("unreviewed")),
        ("/toolCall/content/0/newText", json!("two lines")),
        ("/toolCall/content/0/oldText", Value::Null),
        ("/toolCall/locations/0/path", json!(cwd.join("other.md"))),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(field).unwrap() = value;
        assert!(action(&bad, &cwd).is_none(), "{field}");
    }
    let mut ambiguous = request.clone();
    ambiguous["toolCall"]["content"][0]["oldText"] = json!("one one");
    ambiguous["toolCall"]["content"][0]["newText"] = json!("two one");
    assert!(action(&ambiguous, &cwd).is_none());
    for key in ["filePath", "patchText", "replaceAll", "other"] {
        let mut bad = request.clone();
        bad["toolCall"]["rawInput"][key] = json!(true);
        assert!(action(&bad, &cwd).is_none(), "{key}");
    }
    for name in ["patch", "apply_patch"] {
        let mut bad = request.clone();
        bad["toolCall"]["name"] = json!(name);
        bad["toolCall"]["rawInput"] = json!({
            "patchText":"*** Begin Patch\n*** Delete File: other.md\n*** End Patch"
        });
        assert!(action(&bad, &cwd).is_none(), "{name}");
    }
}
