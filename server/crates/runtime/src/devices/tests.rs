use super::{Signed, init, pairing::admit};
use crate::{Providers, open};
use crate::{db::Db, now, token};
use std::{net::SocketAddr, time::Duration};

#[test]
fn expired_invites_and_modified_rosters_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("device"), "sample pairing test profile").unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], 12345));
    init(&db, addr).unwrap();
    let secret = token();
    let peer = iroh::SecretKey::generate().public().to_string();
    db.remember(
        "invite",
        "active",
        &serde_json::json!({
            "digest": blake3::hash(secret.as_bytes()).as_bytes(),
            "expires": now().saturating_sub(1),
            "used": null
        }),
    )
    .unwrap();
    assert!(admit(&db, peer.clone(), addr, &secret).is_err());
    let mut current = Signed::load(&db).unwrap();
    assert!(!current.roster.members.contains_key(&peer));
    current.roster.members.insert(peer.clone(), addr);
    current.roster.generation += 1;
    assert!(current.verify(&db.id()).is_err());
    assert!(
        current
            .install_if_newer(&Signed::load(&db).unwrap(), &db, &peer)
            .is_err()
    );
    assert_eq!(Signed::load(&db).unwrap().roster.generation, 0);
}

#[tokio::test]
async fn dropping_router_releases_port_and_offline_retains_bound_address() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("device");
    let password = "only a local device test";
    let bind = SocketAddr::from(([127, 0, 0, 1], 0));
    let (runtime, _, control) = open(&path, password, Providers::default(), Some(bind), false)
        .await
        .unwrap();
    let addr = control.app().transport().unwrap().address();
    drop(runtime);
    let guard = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(socket) = std::net::UdpSocket::bind(addr) {
                break socket;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let (runtime, _, offline) = open(&path, password, Providers::default(), None, true)
        .await
        .unwrap();
    assert!(offline.app().transport().is_err());
    drop(runtime);
    drop(guard);
    let (runtime, _, again) = open(&path, password, Providers::default(), Some(bind), false)
        .await
        .unwrap();
    assert_eq!(again.app().transport().unwrap().address(), addr);
    drop(runtime);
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
        serde_json::to_string(&Signed::load(&db).unwrap()).unwrap(),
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
    let peer = iroh::SecretKey::generate().public().to_string();
    db.remember("cursor", &peer, &7_i64).unwrap();
    let mut roster = Signed::load(&db).unwrap().roster;
    roster
        .members
        .insert(peer.clone(), ([127, 0, 0, 1], 12346).into());
    roster.generation += 1;
    let membership = roster.sign(&db).unwrap();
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
        assert_eq!(Signed::load(&db).unwrap().roster.generation, 0);
        assert_eq!(db.local::<i64>("cursor", &peer).unwrap(), Some(7));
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
    assert_eq!(Signed::load(&db).unwrap().roster.generation, 1);
    assert_eq!(db.local::<i64>("cursor", &peer).unwrap(), None);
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
    b.lock().unwrap().fail_receipt_writes(true);
    assert_eq!(join().await.unwrap().unwrap_err().code, "internal");

    // The founder has already consumed the invitation. The joining side
    // must retain only the reservation and publish no partial membership.
    assert_eq!(
        Signed::load(&a.lock().unwrap()).unwrap().roster.generation,
        1
    );
    {
        let db = b.lock().unwrap();
        assert_eq!(Signed::load(&db).unwrap().roster.generation, 0);
        assert!(!db.has_receipt("owner", "join").unwrap());
        assert!(db.local::<[u8; 32]>("joining", "join").unwrap().is_some());
        assert!(events.is_empty());
        db.fail_receipt_writes(false);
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
        assert_eq!(Signed::load(&db).unwrap().roster.generation, 1);
        assert!(db.has_receipt("owner", "join").unwrap());
        assert!(db.local::<[u8; 32]>("joining", "join").unwrap().is_none());
    }
    member.shutdown().await;
    founder.shutdown().await;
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
    let mut roster = Signed::load(&db).unwrap().roster;
    roster
        .members
        .insert(peer.clone(), ([127, 0, 0, 1], 12346).into());
    roster.generation += 1;
    let group = roster.sign(&db).unwrap();
    group.install(&db).unwrap();
    let receive = |after, batch| -> crate::error::Result<bool> {
        let tx = db.transaction()?;
        let changed = sync::receive(&db, &peer, group.roster.generation, after, batch)?;
        tx.commit()?;
        Ok(changed)
    };

    let export =
        |after| replica::export_allowed(&sender, after, &group.roster.authority()).unwrap();
    assert!(!receive(0, export(0)).unwrap());

    // A page of private rows can advance the cursor without a single
    // shared record. An empty terminal page can then leave it in place.
    for id in ["a", "b", "c", "d"] {
        sender.put("private", id, &true).unwrap();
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
            "preference",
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
    assert_eq!(db.local::<i64>("cursor", &peer).unwrap(), Some(4));
    assert_eq!(db.revision().unwrap(), 0);

    sender.put("private", "e", &true).unwrap();
    sender.put("pin", "thread", &true).unwrap();
    let pair = export(4);
    assert_eq!(pair.through, 7); // Two signed records and one filtered row.
    let mut invalid = pair.clone();
    invalid.through = 5;
    assert!(receive(4, invalid.clone()).is_err());
    invalid.through = i64::MAX;
    invalid.more = true;
    assert!(receive(4, invalid.clone()).is_err());
    assert_eq!(db.local::<i64>("cursor", &peer).unwrap(), Some(4));
    assert_eq!(db.revision().unwrap(), 0);

    // The same two records fit exactly in the last two sequence slots.
    invalid.more = false;
    assert!(invalid.continues_from(i64::MAX - 2));
    assert!(!invalid.continues_from(i64::MAX - 1));
    assert!(export(i64::MAX).continues_from(i64::MAX));

    assert!(receive(4, pair).unwrap());
    assert_eq!(db.local::<i64>("cursor", &peer).unwrap(), Some(7));
    assert_eq!(db.revision().unwrap(), 2);
}
