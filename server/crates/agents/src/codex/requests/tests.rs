use super::*;

#[test]
fn project_callbacks_cannot_reuse_a_question_id_or_overlap_a_pending_question() {
    let mut requests = Requests::default();
    let question = json!({"id":1, "method":QUESTION});
    let callback = json!({"id":1, "method":"item/tool/call"});
    requests.register(&question).unwrap();
    assert!(requests.register(&callback).is_err());
    requests.pending = Some(Pending {
        id: json!(1),
        item: "a".to_owned(),
        reply: Box::pin(std::future::pending()),
    });
    assert!(
        requests
            .register(&json!({"id":2,"method":"item/tool/call"}))
            .is_err()
    );
}

#[test]
fn a_replaced_or_resolved_question_cannot_deliver_a_late_answer() {
    for resolved in [true, false] {
        let (send, recv) = tokio::sync::oneshot::channel();
        let mut requests = Requests {
            pending: Some(Pending {
                id: json!("question"),
                item: "a".into(),
                reply: Box::pin(async move { Ok(recv.await?) }),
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
        (
            "item/commandExecution/requestApproval",
            json!({"decision":"decline"}),
        ),
        (
            "item/fileChange/requestApproval",
            json!({"decision":"decline"}),
        ),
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
