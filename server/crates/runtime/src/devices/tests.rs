use super::{
    Impact, init,
    pairing::admit,
    roster::{authority, install, load},
};
use crate::db::fixtures;
use crate::{Providers, open};
use crate::{db::Db, now};
use miso_store::kinds;
use miso_store::testing::Faults;
use miso_sync::{Group, Redemption, Signed};
use std::net::SocketAddr;

fn admitted(db: &Db, peer: &str, address: SocketAddr) -> Group {
    let group = load(db).unwrap();
    let (code, pending) = group.invite(&[1; 32], now()).unwrap();
    let request = Redemption::parse(&code, peer, address).unwrap().request();
    group
        .admit(&db.transport_key(), pending, peer, request, now())
        .unwrap()
        .group
}

#[test]
fn expired_invites_and_modified_rosters_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("device"), "sample pairing test profile").unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], 12345));
    init(&db, addr).unwrap();
    let group = load(&db).unwrap();
    let (code, _) = group.invite(&[2; 32], now()).unwrap();
    let secret = code.rsplit(':').next().unwrap();
    let peer = iroh_base::SecretKey::generate().public().to_string();
    const INVITE: kinds::Local<serde_json::Value> = kinds::Local::new(kinds::private::INVITE);
    db.remember(
        INVITE,
        "active",
        &serde_json::json!({
            "digest": blake3::hash(secret.as_bytes()).as_bytes(),
            "expires": now().saturating_sub(1),
            "used": null
        }),
    )
    .unwrap();
    let request = Redemption::parse(&code, &peer, addr).unwrap().request();
    assert_eq!(
        admit(&db, &peer, request).err().unwrap().code,
        "pairing_failed"
    );
    let group = load(&db).unwrap();
    assert!(!group.members().contains_key(&peer));
    let mut altered = serde_json::to_value(group.signed()).unwrap();
    altered["roster"]["members"][&peer] = serde_json::json!(addr);
    altered["roster"]["generation"] = serde_json::json!(1);
    let current: Signed = serde_json::from_value(altered).unwrap();
    assert!(Group::restore(current.clone(), db.id()).is_err());
    assert!(group.refresh(&peer, current).is_err());
    assert_eq!(load(&db).unwrap().generation(), 0);
}

#[test]
fn v1_membership_signature_and_peer_frames_keep_their_wire_format() {
    use super::wire::{Reply, Request};
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde::{Serialize, de::DeserializeOwned};

    fn unchanged<T: DeserializeOwned + Serialize>(input: &str) {
        let decoded: T = serde_json::from_str(input).unwrap();
        assert_eq!(serde_json::to_string(&decoded).unwrap(), input);
    }

    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("a"), "sample wire profile").unwrap();
    let address = SocketAddr::from(([127, 0, 0, 1], 43210));
    init(&db, address).unwrap();
    let id = db.id();
    let roster = format!(
        r#"{{"founder":"{id}","generation":0,"members":{{"{id}":"{address}"}},"removed":[]}}"#
    );
    let message = format!(r#"["lil-code/members/1",{roster}]"#);
    let signature = URL_SAFE_NO_PAD.encode(db.transport_key().sign(message.as_bytes()).to_bytes());
    let signed = format!(r#"{{"roster":{roster},"signature":"{signature}"}}"#);
    assert_eq!(
        serde_json::to_string(load(&db).unwrap().signed()).unwrap(),
        signed
    );
    unchanged::<Request>(r#"{"Join":{"secret":"fixture","address":"127.0.0.1:1234"}}"#);
    unchanged::<Request>(&format!(
        r#"{{"Pull":{{"membership":{signed},"after":5}}}}"#
    ));
    unchanged::<Reply>(&format!(r#"{{"Members":{signed}}}"#));
    let page = r#"{"generation":1,"after":5,"batch":{"through":9,"more":false,"records":[]}}"#;
    unchanged::<Request>(&format!(r#"{{"Push":{page}}}"#));
    unchanged::<Reply>(&format!(r#"{{"Page":{page}}}"#));
    unchanged::<Reply>(r#""Stored""#);
}

#[tokio::test]
async fn failed_pull_rolls_back_membership_and_cursor_before_any_notification() {
    use super::wire::{Reply, Request};
    use crate::Change;

    // The authenticated transport's handler can be exercised without a socket.
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("member");
    let password = "isolated transaction test";
    let db = Db::open(&path, password).unwrap();
    init(&db, ([127, 0, 0, 1], 12345).into()).unwrap();
    let peer = iroh_base::SecretKey::generate().public().to_string();
    db.remember(kinds::CURSOR, &peer, &7_i64).unwrap();
    let membership = admitted(&db, &peer, ([127, 0, 0, 1], 12346).into()).into_signed();
    drop(db);

    let (_runtime, _, control) = open(&path, password, Providers::default(), None, true)
        .await
        .unwrap();
    let app = control.app();
    let mut events = app.bus.subscribe();
    let pull = |after| {
        let packet = serde_json::to_vec(&Request::Pull {
            membership: membership.clone(),
            after,
        })
        .unwrap();
        app.incoming(peer.clone(), &packet)
    };
    // Installing the new roster clears cursors before the bad export cursor
    // is detected. The transaction must undo both changes on that late error.
    assert!(pull(-1).is_err());
    {
        let db = app.lock().unwrap();
        assert_eq!(load(&db).unwrap().generation(), 0);
        assert_eq!(db.local(kinds::CURSOR, &peer).unwrap(), Some(7));
    }
    assert!(events.is_empty());
    let reply = pull(0).unwrap();
    assert!(matches!(
        serde_json::from_slice::<Reply>(&reply).unwrap(),
        Reply::Page {
            generation: 1,
            after: 0,
            ..
        }
    ));
    assert!(matches!(events.try_recv(), Ok(Change::Refresh)));
    assert!(events.is_empty());
    let db = app.lock().unwrap();
    assert_eq!(load(&db).unwrap().generation(), 1);
    assert_eq!(db.local(kinds::CURSOR, &peer).unwrap(), None);
}

#[tokio::test]
async fn join_retries_the_same_invitation_after_a_local_receipt_failure() {
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let password = "isolated join retry fixture";
    let (_a, _, founder) = open(
        &root.path().join("founder"),
        password,
        Providers::default(),
        None,
        false,
    )
    .await
    .unwrap();
    let (_b, _, member) = open(
        &root.path().join("member"),
        password,
        Providers::default(),
        None,
        false,
    )
    .await
    .unwrap();
    let a = founder.app();
    let b = member.app();
    let invite = a
        .execute(a.owner, "device.invite", json!({"requestId":"invite"}))
        .unwrap();
    let params = json!({"requestId":"join","code":invite["code"]});
    let events = b.bus.subscribe();
    let join = || {
        let b = b.clone();
        let request = params.clone();
        tokio::task::spawn_blocking(move || b.execute(b.owner, "device.join", request))
    };
    b.lock().unwrap().fail_receipt_writes(true).unwrap();
    assert_eq!(join().await.unwrap().unwrap_err().code, "internal");

    // The founder has already consumed the invitation. The joining side
    // must retain only the reservation and publish no partial membership.
    assert_eq!(load(&a.lock().unwrap()).unwrap().generation(), 1);
    {
        let db = b.lock().unwrap();
        assert_eq!(load(&db).unwrap().generation(), 0);
        assert!(!db.has_receipt("owner", "join").unwrap());
        assert!(db.local(kinds::JOINING, "join").unwrap().is_some());
        assert!(events.is_empty());
        db.fail_receipt_writes(false).unwrap();
    }
    let conflict = b.execute(
        b.owner,
        "device.join",
        json!({"requestId":"join","code":"different"}),
    );
    assert_eq!(conflict.unwrap_err().code, "request_conflict");
    for _ in 0..2 {
        assert_eq!(join().await.unwrap().unwrap(), json!({"ok":true}));
    }
    {
        let db = b.lock().unwrap();
        assert_eq!(load(&db).unwrap().generation(), 1);
        assert!(db.has_receipt("owner", "join").unwrap());
        assert!(db.local(kinds::JOINING, "join").unwrap().is_none());
    }
    member.shutdown().await;
    founder.shutdown().await;
}

#[test]
fn peer_history_and_preferences_refresh_clients_without_retiring_workers() {
    use super::sync;
    use crate::{App, Change, db::replica};
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("receiver"), "isolated receiver").unwrap();
    let sender = Db::open(&root.path().join("sender"), "isolated sender").unwrap();
    let peer = sender.id();
    init(&db, ([127, 0, 0, 1], 12345).into()).unwrap();
    let group = admitted(&db, &peer, ([127, 0, 0, 1], 12346).into());
    install(&db, &group).unwrap();
    let app = App::new(db, Providers::default(), None, [0; 32]);
    let mut events = app.bus.subscribe();
    let mut after = 0;
    let mut receive = |expected| {
        let batch = replica::export_allowed(&sender, after, &authority(&group)).unwrap();
        let through = batch.through;
        app.peer_transaction(|db| {
            let update = sync::receive(db, &peer, group.generation(), after, sync::Page(batch))?;
            assert_eq!(update.impact, expected);
            Ok(update)
        })
        .unwrap();
        after = through;
        if expected != Impact::None {
            assert!(matches!(events.try_recv(), Ok(Change::Refresh)));
        }
        assert!(events.is_empty());
    };

    let put = |kind: kinds::Shared<serde_json::Value>, id: &str, body: serde_json::Value| {
        sender.put(kind, id, &body).unwrap()
    };
    put(
        fixtures::PREFERENCE,
        "theme",
        json!({"key":"theme","value":"dark"}),
    );
    receive(Impact::Refresh);
    put(
        fixtures::THREAD,
        "t",
        json!({
            "threadId":"t", "ownerId":peer, "title":"Peer chat", "turnId":"u",
            "agent":"fake", "location":{"kind":"local"}, "access":"none",
            "status":"completed", "updatedAt":1
        }),
    );
    put(
        fixtures::TURN,
        "u",
        json!({
            "threadId":"t", "turnId":"u", "ownerId":peer, "number":1,
            "access":"none", "status":"completed","startedAt":1,"finishedAt":2
        }),
    );
    put(
        fixtures::ENTRY,
        "m",
        json!({
            "threadId":"t", "turnId":"u", "ownerId":peer, "entryId":"m","kind":"message",
            "position":1, "role":"user", "text":"result"
        }),
    );
    receive(Impact::Refresh);
    receive(Impact::None);

    // One account change on an otherwise harmless page must invalidate.
    let id = crate::uid();
    put(
        fixtures::PREFERENCE,
        "theme",
        json!({"key":"theme","value":"light"}),
    );
    put(
        fixtures::ACCOUNT,
        &id,
        json!({
            "accountId":id, "agent":"fake", "name":"Sample", "auth":"none"
        }),
    );
    receive(Impact::Authority);
    put(
        fixtures::PROJECT,
        "p",
        json!({"projectId":"p","name":"Example"}),
    );
    receive(Impact::Authority);

    // A new roster retires sessions even without receiving any records.
    let joining = iroh_base::SecretKey::generate().public().to_string();
    app.peer_transaction(|db| {
        let roster = admitted(db, &joining, ([127, 0, 0, 1], 12347).into()).into_signed();
        let update = sync::pull(db, &peer, roster, 0)?;
        assert_eq!(update.impact, Impact::Authority);
        Ok(update)
    })
    .unwrap();
    assert!(matches!(events.try_recv(), Ok(Change::Refresh)));
    assert!(events.is_empty());
}

#[test]
fn sync_pages_must_advance_unless_empty_and_terminal() {
    use super::sync;
    use crate::db::replica;
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("receiver"), "isolated receiver").unwrap();
    let sender = Db::open(&root.path().join("sender"), "isolated sender").unwrap();
    let peer = sender.id();
    init(&db, ([127, 0, 0, 1], 12345).into()).unwrap();
    let group = admitted(&db, &peer, ([127, 0, 0, 1], 12346).into());
    install(&db, &group).unwrap();
    let receive = |after, batch| -> crate::error::Result<bool> {
        let tx = db.transaction()?;
        let update = sync::receive(&db, &peer, group.generation(), after, sync::Page(batch))?;
        tx.commit()?;
        Ok(update.impact != Impact::None)
    };

    let export = |after| replica::export_allowed(&sender, after, &authority(&group)).unwrap();
    assert!(!receive(0, export(0)).unwrap());

    // A page of private rows can advance the cursor without a single
    // shared record. An empty terminal page can then leave it in place.
    const PRIVATE: kinds::Shared<bool> = kinds::Shared::new("private");
    for id in ["a", "b", "c", "d"] {
        sender.put(PRIVATE, id, &true).unwrap();
    }
    let mut empty = export(0);
    assert_eq!(empty.through, 4);
    empty.more = true;
    assert!(!receive(0, empty.clone()).unwrap());
    let stalled = receive(4, empty.clone());
    empty.more = false;
    assert!(!receive(4, empty).unwrap());

    sender
        .put(
            fixtures::PREFERENCE,
            "theme",
            &json!({"key":"theme","value":"dark"}),
        )
        .unwrap();
    let mut records = export(4);
    records.through = 4;
    let unsequenced = receive(4, records);
    assert!(
        stalled.is_err() && unsequenced.is_err(),
        "accepted stalled page {stalled:?} or unsequenced records {unsequenced:?}"
    );
    assert_eq!(db.local(kinds::CURSOR, &peer).unwrap(), Some(4));
    assert_eq!(db.revision().unwrap(), 0);

    sender.put(PRIVATE, "e", &true).unwrap();
    sender.put(kinds::PIN, "thread", &true).unwrap();
    let pair = export(4);
    assert_eq!(pair.through, 7); // Two signed records and one filtered row.
    let mut invalid = pair.clone();
    invalid.through = 5;
    assert!(receive(4, invalid.clone()).is_err());
    invalid.through = i64::MAX;
    invalid.more = true;
    assert!(receive(4, invalid.clone()).is_err());
    assert_eq!(db.local(kinds::CURSOR, &peer).unwrap(), Some(4));
    assert_eq!(db.revision().unwrap(), 0);

    // The same two records fit exactly in the last two sequence slots.
    invalid.more = false;
    assert!(invalid.continues_from(i64::MAX - 2));
    assert!(!invalid.continues_from(i64::MAX - 1));
    assert!(export(i64::MAX).continues_from(i64::MAX));

    assert!(receive(4, pair).unwrap());
    assert_eq!(db.local(kinds::CURSOR, &peer).unwrap(), Some(7));
    assert_eq!(db.revision().unwrap(), 2);
}

#[test]
fn peer_entries_wait_for_both_parents_and_pruned_ids_keep_the_old_scope() {
    use super::sync;
    use crate::{App, api::owner_grant, db::replica, journal::Next};
    use serde_json::{Value, json};

    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("receiver"), "isolated change receiver").unwrap();
    let sender = Db::open(&root.path().join("sender"), "isolated change sender").unwrap();
    let peer = sender.id();
    init(&db, ([127, 0, 0, 1], 12345).into()).unwrap();
    let group = admitted(&db, &peer, ([127, 0, 0, 1], 12346).into());
    install(&db, &group).unwrap();
    let app = App::new(db, Providers::default(), None, [0; 32]);
    let log = &app.journal;
    let cursor = log.cursor();
    let mut after = 0;
    let mut receive = || {
        let page = replica::export_allowed(&sender, after, &authority(&group)).unwrap();
        let through = page.through;
        app.peer_transaction(|db| {
            sync::receive(db, &peer, group.generation(), after, sync::Page(page))
        })
        .unwrap();
        after = through;
    };
    sender
        .put(
            fixtures::ENTRY,
            "entry",
            &json!({
                "threadId":"chat","turnId":"turn","ownerId":peer,"entryId":"entry","position":1,
                "kind":"message","role":"user","text":"private"
            }),
        )
        .unwrap();
    receive();
    sender
        .put(
            fixtures::TURN,
            "turn",
            &json!({
                "threadId":"chat","turnId":"turn","ownerId":peer,"number":1,"access":"none",
                "status":"completed","startedAt":1,"finishedAt":2
            }),
        )
        .unwrap();
    receive();
    assert_eq!(cursor, log.cursor());
    sender.put(fixtures::THREAD,"chat",&json!({
        "threadId":"chat","turnId":"turn","ownerId":peer,"projectId":"project","accountId":"account",
        "title":"Peer chat","agent":"fake","location":{"kind":"local"},"access":"none",
        "status":"completed","updatedAt":2
    })).unwrap();
    receive();
    let mut grant = owner_grant();
    grant.project_id = Some("project".into());
    grant.account_id = Some("account".into());
    let mut position = log.position(&cursor);
    for name in ["thread", "turn", "entry"] {
        let Next::Event(frame) = log.next(&mut position, &grant) else {
            panic!("missing {name}")
        };
        assert_eq!(frame.name, name);
        let data: Value = serde_json::from_str(&frame.data).unwrap();
        assert_eq!(data["cursor"], log.cursor());
        assert_eq!(frame.id.is_some(), name == "entry");
    }
    {
        let db = app.lock().unwrap();
        let tx = db.transaction().unwrap();
        replica::prune(&db, &peer).unwrap();
        tx.commit().unwrap();
    }
    let mut ids = std::collections::BTreeSet::new();
    while let Next::Event(frame) = log.next(&mut position, &grant) {
        assert_eq!(frame.name, "removed");
        let data: Value = serde_json::from_str(&frame.data).unwrap();
        ids.insert(data["id"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        ids,
        std::collections::BTreeSet::from(["chat".into(), "entry".into(), "turn".into()])
    );
    for (project, account) in [
        (Some("other"), None),
        (Some("project"), Some("other")),
        (None, Some("account")),
    ] {
        grant.project_id = project.map(String::from);
        grant.account_id = account.map(String::from);
        assert!(matches!(
            log.next(&mut log.position(&cursor), &grant),
            Next::Wait
        ));
    }
}
