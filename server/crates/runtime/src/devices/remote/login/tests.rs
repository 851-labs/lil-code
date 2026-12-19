use super::{Agent, Key, Pin, Request, TTL};
use crate::devices::remote::tests::paired::{call, device};
use serde_json::json;
use std::time::Duration;

#[test]
fn peers_cannot_supply_a_callback_url_executable_or_another_identity() {
    let request = json!({
        "key":{"login_id":crate::uid(),"account_id":"a","agent":"codex"},
        "operation":"Begin",
    });
    assert!(serde_json::from_value::<Request>(request.clone()).is_ok());
    for field in ["peer", "executable", "url", "callback", "owner", "token"] {
        let mut invalid = request.clone();
        invalid[field] = "other".into();
        assert!(serde_json::from_value::<Request>(invalid).is_err());
    }
    let mut invalid = request;
    invalid["operation"] = json!({"Complete":{"state":"s","code":"code","redirect_uri":"other"}});
    assert!(serde_json::from_value::<Request>(invalid).is_err());
}

#[tokio::test]
async fn a_pending_browser_flow_expires_and_stops_on_revocation() {
    let root = tempfile::tempdir().unwrap();
    let local = device(&root.path().join("local")).await;
    let other = device(&root.path().join("other")).await;
    let invite = call(&local, "device.invite", json!({"requestId":"invite"}))
        .await
        .unwrap();
    let listener = local.clone();
    let net = listener.net.as_ref().unwrap().clone();
    let service = tokio::spawn(
        net.clone()
            .serve(move |peer, data| listener.incoming(peer.to_string(), &data).ok()),
    );
    call(
        &other,
        "device.join",
        json!({"requestId":"join","code":invite["code"]}),
    )
    .await
    .unwrap();
    let account = call(
        &local,
        "account.save",
        json!({
            "requestId":"account","agent":"codex","name":"Work"
        }),
    )
    .await
    .unwrap();
    let peer = other.lock().unwrap().id();
    let roster = crate::devices::route(&local.lock().unwrap(), &peer)
        .unwrap()
        .1;
    let pin = Pin {
        peer,
        roster,
        key: Key {
            agent: Agent::Codex,
            login_id: crate::uid(),
            account_id: account["accountId"].as_str().unwrap().into(),
        },
    };
    net.close().await;
    service.await.unwrap();
    other.net.as_ref().unwrap().close().await;
    // Only advance the watchdog clock once the real device sockets close.
    tokio::time::pause();
    let expiry = pin.invalidated(&local);
    tokio::pin!(expiry);
    tokio::select! {
        biased;
        _ = &mut expiry => panic!("early expiry"),
        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
    }
    tokio::time::advance(TTL).await;
    assert_eq!(expiry.await.code, "login_expired");
    local
        .execute(
            local.owner,
            "device.revoke",
            json!({
                "requestId":"revoke","deviceId":pin.peer
            }),
        )
        .unwrap();
    assert_eq!(pin.invalidated(&local).await.code, "forbidden");
}
