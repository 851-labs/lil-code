//! Device protocol compatibility is independent of the local HTTP version.

use super::paired::{call, device, paired_start_request, snapshot};
use crate::db::fixtures;
use crate::devices::wire::Reply;
use miso_store::kinds;
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

// The production client always offers v2. Vary only the ALPN here and send
// the same length-prefixed writes if the handshake succeeds. A stream error,
// timeout or malformed reply must never count as a rejected handshake.
async fn exchange(
    client: &iroh::Endpoint,
    target: &iroh::EndpointAddr,
    alpn: &[u8],
    payload: &[u8],
) -> std::result::Result<Reply, iroh::endpoint::ConnectError> {
    timeout(Duration::from_secs(10), async {
        let connection = client.connect(target.clone(), alpn).await?;
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        send.write_all(&(payload.len() as u32).to_be_bytes())
            .await
            .unwrap();
        send.write_all(payload).await.unwrap();
        send.finish().unwrap();
        let bytes = recv.read_to_end(64 * 1024).await.unwrap();
        let (length, body) = bytes.split_at(4);
        assert_eq!(length, (body.len() as u32).to_be_bytes());
        Ok(serde_json::from_slice(body).unwrap())
    })
    .await
    .expect("loopback device exchange timed out")
}

#[tokio::test]
async fn incompatible_device_cannot_start_or_replicate_and_local_work_continues() {
    use crate::{db::replica, devices::roster};
    use iroh::{
        Endpoint, EndpointAddr, RelayMode,
        endpoint::{
            BindOpts, ConnectError, ConnectingError, ConnectionError, NetReportConfig,
            PortmapperConfig, TransportErrorCode, presets,
        },
    };

    let root = tempfile::tempdir().unwrap();
    let host = device(&root.path().join("host")).await;
    let controller = device(&root.path().join("controller")).await;
    let net = host.net.as_ref().unwrap().clone();
    let target = EndpointAddr::new(host.lock().unwrap().public_key()).with_ip_addr(net.address());
    let owner = host.clone();
    let server = tokio::spawn(
        net.clone()
            .serve(move |peer, packet| owner.incoming(peer.to_string(), &packet).ok()),
    );
    let mut start = paired_start_request(&host, &controller, root.path()).await;
    start.as_object_mut().unwrap().remove("ownerId");
    start["prompt"] = json!("complete");
    call(
        &controller,
        "preferences.set",
        json!({"requestId":"theme","key":"theme","value":"dark"}),
    )
    .await
    .unwrap();
    let (key, remote, push, through) = {
        let db = controller.lock().unwrap();
        let group = roster::load(&db).unwrap();
        let owner = target.id.to_string();
        let (_, signature) = group.route(&owner).unwrap();
        let batch = replica::export_allowed(&db, 0, &roster::authority(&group)).unwrap();
        let remote =
            json!({"Remote":{"owner":owner,"roster":signature,"command":{"Thread":start}}});
        let push = json!({"Push":{"generation":group.generation(),"after":0,"batch":batch}});
        (
            db.transport_key(),
            serde_json::to_vec(&remote).unwrap(),
            serde_json::to_vec(&push).unwrap(),
            batch.through,
        )
    };
    let peer = key.public().to_string();
    let client = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .relay_mode(RelayMode::Disabled)
        .clear_address_lookup()
        .portmapper_config(PortmapperConfig::Disabled)
        .net_report_config(NetReportConfig::minimal())
        .clear_ip_transports()
        .bind_addr_with_opts(
            "127.0.0.1:0",
            BindOpts::default()
                .set_prefix_len(8)
                .set_is_default_route(false),
        )
        .unwrap()
        .bind()
        .await
        .unwrap();

    let revision = host.lock().unwrap().revision().unwrap();
    let events = host.bus.subscribe();
    for frame in [&remote, &push] {
        let Err(ConnectError::Connecting {
            source:
                ConnectingError::ConnectionError {
                    source: ConnectionError::ConnectionClosed(close),
                    ..
                },
            ..
        }) = exchange(&client, &target, b"miso/device/1", frame).await
        else {
            panic!("expected the peer to reject protocol negotiation");
        };
        // TLS no_application_protocol. An unreachable endpoint cannot pass.
        assert_eq!(close.error_code, TransportErrorCode::crypto(120));
    }
    let namespace = format!("device:{peer}");
    {
        let db = host.lock().unwrap();
        assert_eq!(db.revision().unwrap(), revision);
        assert!(!db.has_receipt(&namespace, "start").unwrap());
        assert!(db.list(kinds::THREAD).unwrap().is_empty());
        assert!(db.list(fixtures::PREFERENCE).unwrap().is_empty());
        assert_eq!(db.read_local(kinds::CURSOR, &peer).unwrap(), None);
        assert!(events.is_empty());
    }
    start["requestId"] = json!("local");
    let local = call(&host, "thread.start", start).await.unwrap();
    snapshot(&host, &local, "completed").await;

    // The same paired key, socket and payloads must work under v2.
    let Reply::Remote(Ok(receipt)) = exchange(&client, &target, b"miso/device/2", &remote)
        .await
        .unwrap()
    else {
        panic!("the compatible controller must be able to start a turn");
    };
    assert_ne!(receipt["threadId"], local["threadId"]);
    snapshot(&host, &receipt, "completed").await;
    assert!(matches!(
        exchange(&client, &target, b"miso/device/2", &push)
            .await
            .unwrap(),
        Reply::Stored
    ));
    {
        let db = host.lock().unwrap();
        assert!(db.has_receipt(&namespace, "start").unwrap());
        assert_eq!(db.read_local(kinds::CURSOR, &peer).unwrap(), Some(through));
        assert_eq!(
            db.read(fixtures::PREFERENCE, "theme").unwrap()["value"],
            "dark"
        );
    }
    client.close().await;
    controller.net.as_ref().unwrap().close().await;
    net.close().await;
    server.await.unwrap();
}
