//! Scripted loopback responses exercise the current public client. These are
//! simulated peers, not historical server binaries or live authorization tests.
#![forbid(unsafe_code)]

mod support;

use lil_code_client::{Client, Error};
use lil_code_protocol::{
    Empty, StartTurn,
    methods::{API_LIST, CLIENT_CURRENT, SERVER_HELLO, TURN_START, TURN_STEER},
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
async fn nested_catalog_additions_break_typed_decoding_but_survive_json_discovery() {
    let mut info = json!(TURN_STEER.info());
    info["futureHint"] = json!({"limit": 3});
    let catalog = json!({"methods": [info]});
    let step = query("api.list", catalog.clone());
    // Comparing two reads is safe. A failed mutation decode needs reconciliation.
    scripted(vec![step.clone(), step], async |client| {
        assert!(matches!(
            client.request(API_LIST, &Empty {}).await,
            Err(Error::InvalidResponse(200))
        ));
        let full = client.request_json(API_LIST, &Empty {}).await.unwrap();
        assert_eq!(full, catalog);
    })
    .await;
}

#[derive(Debug, PartialEq, Eq)]
enum Steering {
    IncompatibleVersion,
    Unsupported,
    MissingGrant,
    Advertised,
}

// Example caller policy for showing a control. The client does not negotiate
// automatically. Only the server authorizes the specific project and turn.
async fn steering(client: &Client) -> Steering {
    let hello = client.request(SERVER_HELLO, &Empty {}).await.unwrap();
    if hello.version != 1 {
        return Steering::IncompatibleVersion;
    }
    if !hello.capabilities.iter().any(|c| c == "turnSteer") {
        return Steering::Unsupported;
    }
    let catalog = client.request_json(API_LIST, &Empty {}).await.unwrap();
    let required = TURN_STEER.info();
    let advertised = catalog["methods"].as_array().unwrap().iter().any(|m| {
        m["name"] == required.name && m["grant"] == required.grant && m["mutation"] == true
    });
    if !advertised {
        return Steering::Unsupported;
    }
    let grant = client.request(CLIENT_CURRENT, &Empty {}).await.unwrap();
    if grant.allows(&required.grant) {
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
                "capabilities":capabilities
            }),
        )
    };
    let v1 = hello(1, json!(["turnSteer", "futureFeature"]));
    let list = query("api.list", json!({"methods":[TURN_STEER.info()]}));
    let grant = |scope: &str| {
        query(
            "client.current",
            json!({"clientId":"test", "scopes":[scope]}),
        )
    };
    // A shape-compatible version 2 hello decodes as Hello. The caller stops.
    for (steps, expected) in [
        (
            vec![hello(2, json!(["turnSteer"]))],
            Steering::IncompatibleVersion,
        ),
        (vec![hello(1, json!(["sse"]))], Steering::Unsupported),
        (
            vec![
                v1.clone(),
                query("api.list", json!({"methods":[API_LIST.info()]})),
            ],
            Steering::Unsupported,
        ),
        (
            vec![v1.clone(), list.clone(), grant("read")],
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
async fn strict_input_and_unknown_receipt_fields_have_different_failure_modes() {
    let mut extended = TURN_START.example();
    extended["futureOption"] = json!(true);
    assert!(serde_json::from_value::<StartTurn>(extended.clone()).is_err());
    // Raw calls forward the original JSON. The peer simulates a strict server.
    let rejected = json!({"error":{"code":"invalid_params","message":"Unknown option"}});
    let invalid = ("turn.start", extended.clone(), "400 Bad Request", rejected);
    let input = json!({"requestId":"other","threadId":"t1","prompt":"Different command"});
    let turn: StartTurn = serde_json::from_value(input.clone()).unwrap();
    let receipt = json!({"threadId":"t1","turnId":"u1","futureField":true});
    let accepted = ("turn.start", input, "200 OK", receipt);
    scripted(vec![invalid, accepted], async |client| {
        assert!(matches!(
            client.call(TURN_START.name(), &extended).await,
            Err(Error::Rejected { status: 400, code, .. }) if code == "invalid_params"
        ));
        // This command may have committed. Never retry to get a JSON response.
        assert!(matches!(
            client.request(TURN_START, &turn).await,
            Err(Error::InvalidResponse(200))
        ));
    })
    .await;
}
