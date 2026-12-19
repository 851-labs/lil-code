#![forbid(unsafe_code)]

use lil_code_protocol::{
    Access, Account, Ack, Catalog, Decision, Empty, Location, Receipt, Remote, Respond,
    SaveAccount, StartThread, StartTurn,
    methods::{
        ACCOUNT_SAVE, API_LIST, APPROVAL_RESPOND, Method, REMOTE_APPROVAL_RESPOND, THREAD_START,
        TURN_START,
    },
};
use serde_json::{from_value, json, to_value};

#[test]
fn typed_methods_advertise_their_wire_name_and_required_authority() {
    fn check<I, O>(method: Method<I, O>, name: &str, grant: &str, mutation: bool) {
        let info = method.info();
        assert_eq!(method.name(), name);
        assert_eq!(info.name, name);
        assert_eq!(info.grant, grant, "{name}");
        assert_eq!(info.mutation, mutation, "{name}");
    }

    check::<Empty, Catalog>(API_LIST, "api.list", "discover", false);
    check::<SaveAccount, Account>(ACCOUNT_SAVE, "account.save", "admin", true);
    check::<StartThread, Receipt>(THREAD_START, "thread.start", "run", true);
    check::<StartTurn, Receipt>(TURN_START, "turn.start", "run", true);
    check::<Respond, Ack>(APPROVAL_RESPOND, "approval.respond", "approve", true);
    check::<Remote<Respond>, Ack>(
        REMOTE_APPROVAL_RESPOND,
        "remote.approval.respond",
        "admin",
        true,
    );
}

#[test]
fn thread_start_defaults_to_local_read_only_and_requires_an_explicit_worktree_base() {
    let mut request = json!({"requestId":"r1", "projectId":"p1", "prompt":"Review"});
    let start: StartThread = from_value(request.clone()).unwrap();
    assert!(matches!(start.location, Location::Local));
    assert!(matches!(start.access, Access::Read));

    request["location"] = json!({"kind":"newWorktree"});
    assert!(from_value::<StartThread>(request.clone()).is_err());
    request["location"]["base"] = json!("main");
    let worktree: StartThread = from_value(request.clone()).unwrap();
    assert_eq!(to_value(worktree.location).unwrap(), request["location"]);
}

#[test]
fn explicit_subscription_mode_is_strict_and_absent_on_legacy_writes() {
    let mut request = json!({"requestId":"r","projectId":"p","prompt":"Review"});
    let legacy: StartThread = from_value(request.clone()).unwrap();
    assert!(to_value(legacy).unwrap().get("subscriptionMode").is_none());
    for mode in ["chat", "project"] {
        request["subscriptionMode"] = json!(mode);
        let start: StartThread = from_value(request.clone()).unwrap();
        assert_eq!(to_value(&start).unwrap()["subscriptionMode"], mode);
        let mut paired = request.clone();
        paired["ownerId"] = json!("host");
        let remote: Remote<StartThread> = from_value(paired).unwrap();
        assert_eq!(to_value(remote.command).unwrap(), to_value(start).unwrap());
    }
    for invalid in [
        json!(null),
        json!("auto"),
        json!({"project":null}),
        json!(true),
    ] {
        request["subscriptionMode"] = invalid;
        assert!(from_value::<StartThread>(request.clone()).is_err());
        let mut paired = request.clone();
        paired["ownerId"] = json!("host");
        assert!(from_value::<Remote<StartThread>>(paired).is_err());
    }
}

#[test]
fn follow_up_omits_empty_attachments_and_preserves_explicit_ids() {
    let mut request = json!({"requestId":"r2", "threadId":"t1", "prompt":"Continue"});
    let mut turn: StartTurn = from_value(request.clone()).unwrap();
    assert!(turn.attachment_ids.is_empty());
    assert_eq!(to_value(&turn).unwrap(), request);
    turn.attachment_ids.push("upload".into());
    request["attachmentIds"] = json!(["upload"]);
    assert_eq!(to_value(turn).unwrap(), request);
}

#[test]
fn remote_approval_only_adds_owner_id_to_a_strict_single_action_decision() {
    let mut request = json!({
        "requestId":"r3", "threadId":"t1", "turnId":"u1",
        "approvalId":"a1", "decision":"allowOnce"
    });
    assert!(from_value::<Remote<Respond>>(request.clone()).is_err());
    request["ownerId"] = json!("device-b");
    assert!(from_value::<Respond>(request.clone()).is_err());
    let remote: Remote<Respond> = from_value(request.clone()).unwrap();
    assert_eq!(remote.owner_id, "device-b");
    assert!(matches!(remote.command.decision, Decision::AllowOnce));
    assert_eq!(to_value(remote).unwrap(), request);

    request["decision"] = json!("alwaysAllow");
    assert!(from_value::<Remote<Respond>>(request.clone()).is_err());
    request["decision"] = json!("deny");
    request["token"] = json!("synthetic");
    assert!(from_value::<Remote<Respond>>(request).is_err());
}
