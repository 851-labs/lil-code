use super::*;

#[test]
fn only_concrete_once_only_commands_reach_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let item = json!({"type":"commandExecution","status":"inProgress","id":"one","command":"make test","cwd":cwd});
    let request = json!({"command":"make test","cwd":cwd,"itemId":"one","availableDecisions":["accept","decline"]});
    assert_eq!(
        action(COMMAND, &request, &cwd, &item).unwrap()["command"],
        "make test"
    );
    for (field, value) in [
        ("command", json!("")),
        ("command", json!("changed")),
        ("itemId", json!("other")),
        ("kind", json!("writeStdin")),
        ("environmentId", json!("other")),
        ("unknownScope", json!("session")),
        ("availableDecisions", json!(["acceptForSession", "decline"])),
        ("availableDecisions", json!({"unknown":true})),
        ("cwd", json!("/")),
        ("networkApprovalContext", json!({"host":"example.test"})),
        ("additionalPermissions", json!({"network":{"enabled":true}})),
    ] {
        let mut p = request.clone();
        p[field] = value;
        assert!(action(COMMAND, &p, &cwd, &item).is_none(), "{field}");
    }
    assert!(action("future/requestApproval", &request, &cwd, &item).is_none());
    assert!(action(COMMAND, &request, &cwd, &Value::Null).is_none());
    for (field, value) in [
        ("status", "completed"),
        ("type", "fileChange"),
        ("cwd", "/"),
    ] {
        let mut changed = item.clone();
        changed[field] = json!(value);
        assert!(
            action(COMMAND, &request, &cwd, &changed).is_none(),
            "{field}"
        );
    }
}

#[test]
fn file_grants_need_a_matching_patch_in_the_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    std::os::unix::fs::symlink("/", cwd.join("escape")).unwrap();
    let request = json!({"itemId":"one"});
    let mut item = json!({"type":"fileChange","status":"inProgress","id":"one"});
    assert!(action(FILE, &request, &cwd, &item).is_none());
    for (file, target, ok) in [
        ("src/new.rs", None, true),
        ("escape/etc/passwd", None, false),
        ("../sibling", None, false),
        ("a", Some("/outside"), false),
        ("a", Some("b"), true),
    ] {
        item["changes"] =
            json!([{"path":file,"diff":"+sample","kind":{"type":"update","move_path":target}}]);
        assert_eq!(action(FILE, &request, &cwd, &item).is_some(), ok, "{file}");
    }
    assert!(action(FILE, &json!({"itemId":"one","grantRoot":cwd}), &cwd, &item).is_none());
    assert!(action(FILE, &json!({"itemId":"one","changes":[]}), &cwd, &item).is_none());
    let preview = action(FILE, &request, &cwd, &item).unwrap();
    std::os::unix::fs::symlink("/", cwd.join("b")).unwrap();
    assert!(!valid_paths(&cwd, &preview));
}

#[tokio::test]
async fn replacing_an_item_withdraws_the_original_decision() {
    for update in [
        json!({"item":{"type":"commandExecution","id":"a","command":"changed"}}),
        json!({"item":{"type":"commandExecution","id":"a","cwd":"/other"}}),
        json!({"item":{"type":"fileChange","id":"a","changes":[{"path":"other"}]}}),
        json!({"itemId":"a","changes":[{"diff":"+different"}]}),
        json!({"itemId":"a","path":"new-target"}),
        json!({"itemId":"a","command":"different"}),
    ] {
        let (send, recv) = tokio::sync::oneshot::channel();
        let mut requests = Requests {
            pending: Some(Pending {
                id: json!(42),
                item: "a".into(),
                reply: Reply::Approval {
                    action: json!({}),
                    decision: Box::pin(async move { Ok(recv.await?) }),
                },
            }),
            ..Requests::default()
        };
        assert!(
            futures_util::poll!(Box::pin(
                requests.pending.as_mut().unwrap().answer(Path::new("/"))
            ))
            .is_pending()
        );
        assert!(requests.invalidate("b").is_none());
        let item = item_id("item/updated", &update).unwrap().unwrap();
        assert_eq!(requests.invalidate(item), Some(decision(&json!(42), false)));
        assert!(requests.pending.is_none());
        assert!(send.send(true).is_err());
        assert!(requests.invalidate(item).is_none());
    }
}

#[test]
fn a_replaced_or_resolved_question_cannot_deliver_a_late_answer() {
    for resolved in [true, false] {
        let (send, recv) = tokio::sync::oneshot::channel();
        let mut requests = Requests {
            pending: Some(Pending {
                id: json!("question"),
                item: "a".into(),
                reply: Reply::Question(Box::pin(async move { Ok(recv.await?) })),
            }),
            ..Requests::default()
        };

        requests.resolved(&json!("unrelated"));
        assert!(requests.pending.is_some());
        assert!(requests.invalidate("b").is_none());
        if resolved {
            requests.resolved(&json!("question"));
        } else {
            assert_eq!(
                requests.invalidate("a"),
                Some(json!({"id": "question", "result": {"answers": {}}}))
            );
        }
        assert!(requests.pending.is_none());
        assert!(send.send(json!({"answers": {"q": ["late"]}})).is_err());
    }
}

#[test]
fn replacement_updates_must_identify_one_item() {
    assert!(item_id("item/started", &json!({"item":{}})).is_err());
    assert!(item_id("item/completed", &json!({"itemId":"a"})).is_err());
    assert!(item_id("item/fileChange/patchUpdated", &json!({"changes":[]})).is_err());
    let ambiguous = json!({"itemId":"a","item":{"id":"b"}});
    assert!(item_id("item/started", &ambiguous).is_err());
    let changed = json!({"itemId":"a","changes":[]});
    assert_eq!(
        item_id("item/fileChange/patchUpdated", &changed).unwrap(),
        Some("a")
    );
}

#[test]
fn untrusted_input_and_tool_requests_cannot_delegate_permissions() {
    for (method, result) in [
        ("item/tool/requestUserInput", json!({"answers":{}})),
        ("item/tool/call", json!({"success":false,"contentItems":[]})),
        (
            "item/permissions/requestApproval",
            json!({"permissions":{},"scope":"turn"}),
        ),
        (
            "mcpServer/elicitation/request",
            json!({"action":"decline","content":null,"_meta":null}),
        ),
    ] {
        let frame = json!({"id":"x","method":method,"params":{"answers":{"a":"accept"}}});
        assert_eq!(refuse(&frame), json!({"id":"x","result":result}));
    }
}
