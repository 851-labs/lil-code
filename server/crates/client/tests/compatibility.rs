//! Scripted loopback peers exercise the current public client. Historical
//! binaries and live authorization have separate integration tests.
#![forbid(unsafe_code)]

mod support;

use miso_client::{Client, Error};
use miso_protocol::{
    Catalog, Empty, Location, Respond, StartTurn, Status, ThreadQuery,
    methods::{
        API_LIST, APPROVAL_RESPOND, CLIENT_CURRENT, PREFERENCES_READ, SERVER_HELLO, THREAD_READ,
        TURN_START, TURN_STEER,
    },
};
use serde_json::{Value, json};
use std::time::Duration;
use support::{TOKEN, request};
use tokio::{io::AsyncWriteExt, net::TcpListener, time::timeout};

type Step = (&'static str, Value, &'static str, Value);

fn query(method: &'static str, response: Value) -> Step {
    (method, json!({}), "200 OK", response)
}

// Keep accepting until the client returns. An extra request (including a
// retry after an unreadable success) fails immediately without timing sleeps.
async fn scripted(steps: Vec<Step>, exercise: impl AsyncFnOnce(&Client)) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let client = Client::new(&url, TOKEN.into()).unwrap();
    let mut steps = steps.into_iter();
    let serve = async {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (method, input, status, reply) = steps.next().expect("unexpected request");
            let (head, bytes) = request(&mut socket).await;
            assert_eq!(
                head.lines().next().unwrap(),
                format!("POST /v1/{method} HTTP/1.1")
            );
            assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), input);
            let body = reply.to_string();
            let response = format!(
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    };
    timeout(Duration::from_secs(5), async {
        tokio::select! {
            _ = serve => unreachable!(),
            () = exercise(&client) => {}
        }
    })
    .await
    .unwrap();
    assert_eq!(steps.len(), 0, "missing expected requests");
}

#[tokio::test]
async fn typed_discovery_ignores_additions_while_json_preserves_them() {
    let mut info = json!(TURN_STEER.info());
    info["futureHint"] = json!({"limit": 3});
    let catalog = json!({"methods": [info], "futureCatalog": true});
    // The shared decoder used outside HTTP remains strict.
    assert!(serde_json::from_value::<Catalog>(catalog.clone()).is_err());
    let step = query("api.list", catalog.clone());
    // Comparing two reads is safe. A failed mutation decode needs reconciliation.
    scripted(vec![step.clone(), step], async |client| {
        let typed = client.request(API_LIST, &Empty {}).await.unwrap();
        assert_eq!(typed.methods[0].name, "turn.steer");
        assert_eq!(typed.methods[0].grant, "run");
        let full = client.request_json(API_LIST, &Empty {}).await.unwrap();
        assert_eq!(full, catalog);
    })
    .await;
}

#[derive(Debug, PartialEq, Eq)]
enum Steering {
    IncompatibleVersion,
    Unsupported,
    UnknownGrant,
    MissingGrant,
    Advertised,
}

// Example caller policy for showing a control. The client does not negotiate
// automatically. Only the server authorizes the specific project and turn.
async fn steering(client: &Client) -> Steering {
    let discovery = match client.discover().await {
        Err(Error::UnsupportedVersion(_)) => return Steering::IncompatibleVersion,
        response => response.unwrap(),
    };
    if !discovery.has_capability("turnSteer") || !discovery.supports(TURN_STEER) {
        return Steering::Unsupported;
    }
    let Some(grant) = discovery.grant else {
        return Steering::UnknownGrant;
    };
    if grant.allows(&TURN_STEER.info().grant) {
        Steering::Advertised
    } else {
        Steering::MissingGrant
    }
}

#[tokio::test]
async fn caller_can_distinguish_version_feature_and_scope_without_sending_a_command() {
    let hello = |version, capabilities: Value| {
        query(
            "server.hello",
            json!({
                "version":version, "deviceId":"test", "maxRequestBytes":4096,
                "capabilities":capabilities, "futureLimit": 64
            }),
        )
    };
    let v1 = hello(1, json!(["turnSteer", "futureFeature"]));
    let earlier = query("api.list", json!({"methods":[TURN_STEER.info()]}));
    let list = query(
        "api.list",
        json!({"methods":[TURN_STEER.info(), CLIENT_CURRENT.info()]}),
    );
    let mut changed_scope = json!(TURN_STEER.info());
    changed_scope["grant"] = json!("read");
    let mut changed_effect = json!(TURN_STEER.info());
    changed_effect["mutation"] = json!(false);
    let grant = |scope: &str| {
        query(
            "client.current",
            json!({"clientId":"test", "scopes":[scope]}),
        )
    };
    // Only the explicit typed hello checks the major. There is no hidden probe.
    for (steps, expected) in [
        (
            vec![hello(2, json!(["turnSteer"]))],
            Steering::IncompatibleVersion,
        ),
        (
            vec![hello(1, json!(["sse"])), earlier.clone()],
            Steering::Unsupported,
        ),
        (vec![v1.clone(), earlier], Steering::UnknownGrant),
        (
            vec![
                v1.clone(),
                query("api.list", json!({"methods":[changed_scope]})),
            ],
            Steering::Unsupported,
        ),
        (
            vec![
                v1.clone(),
                query("api.list", json!({"methods":[changed_effect]})),
            ],
            Steering::Unsupported,
        ),
        (
            vec![
                v1.clone(),
                query("api.list", json!({"methods":[API_LIST.info()]})),
            ],
            Steering::Unsupported,
        ),
        (
            vec![v1.clone(), list.clone(), grant("futureRun")],
            Steering::MissingGrant,
        ),
        (vec![v1, list, grant("run")], Steering::Advertised),
    ] {
        scripted(steps, async |client| {
            assert_eq!(steering(client).await, expected);
        })
        .await;
    }
}

#[tokio::test]
async fn writes_stay_strict_and_additive_or_unreadable_receipts_never_trigger_a_retry() {
    let mut extended = TURN_START.example();
    extended["futureOption"] = json!(true);
    assert!(serde_json::from_value::<StartTurn>(extended.clone()).is_err());
    // Raw calls forward the original JSON. The peer simulates a strict server.
    let rejected =
        json!({"error":{"code":"invalid_params","message":"Unknown option","futureHint":3}});
    let invalid = ("turn.start", extended.clone(), "400 Bad Request", rejected);
    let input = json!({"requestId":"other","threadId":"t1","prompt":"Different command"});
    let turn: StartTurn = serde_json::from_value(input.clone()).unwrap();
    let receipt = json!({"threadId":"t1","turnId":"u1","futureField":true});
    let accepted = ("turn.start", input, "200 OK", receipt);
    let mut last = turn.clone();
    last.request_id = "last".into();
    let malformed = (
        "turn.start",
        json!(last),
        "200 OK",
        json!({"threadId":"t1"}),
    );
    scripted(vec![invalid, accepted, malformed], async |client| {
        assert!(matches!(
            client.call(TURN_START.name(), &extended).await,
            Err(Error::Rejected { status: 400, code, .. }) if code == "invalid_params"
        ));
        let receipt = client.request(TURN_START, &turn).await.unwrap();
        assert_eq!(receipt.turn_id, "u1");
        // A malformed success can still follow a committed command.
        assert!(matches!(
            client.request(TURN_START, &last).await,
            Err(Error::InvalidResponse(200))
        ));
    })
    .await;
}

#[tokio::test]
async fn changed_hello_shape_still_identifies_the_wrong_api_major() {
    let future = json!({"version":2,"differentIdentity":"host"});
    let step = query("server.hello", future.clone());
    let malformed = query("server.hello", json!({"version":"1"}));
    scripted(vec![step.clone(), step, malformed], async |client| {
        assert!(matches!(
            client.request(SERVER_HELLO, &Empty {}).await,
            Err(Error::UnsupportedVersion(2))
        ));
        assert_eq!(
            client.request_json(SERVER_HELLO, &Empty {}).await.unwrap(),
            future
        );
        assert!(matches!(
            client.request(SERVER_HELLO, &Empty {}).await,
            Err(Error::InvalidResponse(200))
        ));
    })
    .await;
}

fn thread_read(snapshot: Value) -> Step {
    (
        "thread.read",
        json!({"threadId":"t1","before":null,"limit":null}),
        "200 OK",
        snapshot,
    )
}

#[tokio::test]
async fn nested_additions_keep_history_and_the_entire_pending_action() {
    let input = ThreadQuery {
        thread_id: "t1".into(),
        before: None,
        limit: None,
    };
    let action = json!({"kind":"futureAction","parameters":{"command":["fake"],"mode":"new"}});
    let snapshot = json!({
        "seq":4,"cursor":"sample","futureSnapshot":{},
        "thread":{
            "threadId":"t1","projectId":"p1","ownerId":"d1","title":"Demo","agent":"fake",
            "turnId":"u1","status":"waiting","updatedAt":4,"access":"read","futureThread":true,
            "location":{"kind":"newWorktree","base":"main"},
            "origin":{
                "operation":"fork","sourceThreadId":"t0","sourceTurnId":"u0","inheritedTurns":1,
                "providerContext":"fresh","filesRestored":false,"futureOrigin":4
            }
        },
        "turns":[{
            "threadId":"t1","ownerId":"d1","turnId":"u1","number":1,"startedAt":1,"finishedAt":null,"access":"read","status":"waiting","futureTurn":[2]
        }],
        "question":null,"entries":[],
        "pending":[{
            "threadId":"t1","turnId":"u1","approvalId":"a1","agent":"fake","cwd":".",
            "action":action,"scope":"future","choices":["futureChoice"],"expiresAt":100,"futureApproval":true
        }]
    });
    let mut unknown_status = snapshot.clone();
    unknown_status["turns"][0]["status"] = json!("futureStatus");
    let mut malformed_status = snapshot.clone();
    malformed_status["turns"][0]["status"] = json!({"completed":null});
    let mut unknown_location = snapshot.clone();
    unknown_location["thread"]["location"] = json!({"kind":"futureLocation"});
    let steps = vec![
        thread_read(snapshot),
        thread_read(unknown_status.clone()),
        thread_read(unknown_status.clone()),
        thread_read(unknown_location),
        thread_read(malformed_status),
    ];
    scripted(steps, async |client| {
        let page = client.request(THREAD_READ, &input).await.unwrap();
        assert!(matches!(page.thread.location, Location::NewWorktree { base } if base == "main"));
        assert_eq!(page.thread.origin.unwrap().source_thread_id, "t0");
        assert!(matches!(page.turns[0].status, Status::Waiting));
        assert_eq!(page.pending[0].action, action);
        assert_eq!(page.pending[0].choices, ["futureChoice"]);

        // A new state has no safe conversion to a known enum. Raw reads
        // preserve it for clients that can display unfamiliar data.
        assert!(matches!(
            client.request(THREAD_READ, &input).await,
            Err(Error::InvalidResponse(200))
        ));
        assert_eq!(
            client.request_json(THREAD_READ, &input).await.unwrap(),
            unknown_status
        );
        // Reject the unknown location and the object masquerading as a
        // completed state.
        for _ in 0..2 {
            assert!(matches!(
                client.request(THREAD_READ, &input).await,
                Err(Error::InvalidResponse(200))
            ));
        }
    })
    .await;
}

#[tokio::test]
async fn map_keys_survive_and_unrecognized_permissions_do_not_confer_access() {
    let preferences = json!({"theme":"dark","shortcuts":{"future.command":"F1"},"future":{}});
    let grant = json!({"clientId":"c1","scopes":["futureScope"],"admin":true});
    let steps = vec![
        query("preferences.read", preferences),
        query("client.current", grant),
    ];
    scripted(steps, async |client| {
        let prefs = client.request(PREFERENCES_READ, &Empty {}).await.unwrap();
        assert_eq!(prefs.shortcuts["future.command"], "F1");
        let grant = client.request(CLIENT_CURRENT, &Empty {}).await.unwrap();
        for scope in ["admin", "run", "approve"] {
            assert!(!grant.allows(scope));
        }
    })
    .await;
}

#[tokio::test]
async fn an_unfamiliar_approval_result_cannot_acknowledge_a_decision() {
    let input = APPROVAL_RESPOND.example();
    let deny: Respond = serde_json::from_value(input.clone()).unwrap();
    let reply = json!({"approved":true,"ok":"accepted"});
    let step = ("approval.respond", input, "200 OK", reply);
    scripted(vec![step], async |client| {
        assert!(matches!(
            client.request(APPROVAL_RESPOND, &deny).await,
            Err(Error::InvalidResponse(200))
        ));
    })
    .await;
}

#[tokio::test]
async fn conflicting_catalog_entries_never_trigger_a_privileged_probe() {
    let hello = query(
        "server.hello",
        json!({
            "version":1, "deviceId":"test", "maxRequestBytes":4096, "capabilities":[]
        }),
    );
    let mut conflict = json!(CLIENT_CURRENT.info());
    conflict["mutation"] = json!(true);
    let list = query(
        "api.list",
        json!({"methods":[CLIENT_CURRENT.info(), conflict]}),
    );
    scripted(vec![hello, list], async |client| {
        assert!(matches!(
            client.discover().await,
            Err(Error::InvalidResponse(200))
        ));
    })
    .await;
}
