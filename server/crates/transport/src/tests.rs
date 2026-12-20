//! Inspect private socket configuration, concurrency limits and framing.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn local() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
}

#[tokio::test]
async fn only_explicit_addresses_and_loopback_dials() {
    for addr in [
        "0.0.0.0:0",
        "[::1]:0",
        "224.0.0.1:12345",
        "255.255.255.255:12345",
    ] {
        assert!(
            Transport::bind(SecretKey::generate(), addr.parse().unwrap())
                .await
                .is_err()
        );
    }
    let t = Transport::bind(SecretKey::generate(), local())
        .await
        .unwrap();
    assert_eq!(t.address().ip(), local().ip());
    assert_ne!(t.address().port(), 0);
    assert_eq!(t.endpoint.bound_sockets(), vec![t.address()]);
    assert!(t.endpoint.addr().relay_urls().next().is_none());
    assert!(!t.accepts("192.0.2.2:12345".parse().unwrap()));
    assert!(!t.accepts(local()));
    t.close().await;
}

#[tokio::test]
async fn busy_peers_reject_excess_requests_and_recover() {
    let origin = Transport::bind(SecretKey::generate(), local())
        .await
        .unwrap();
    let target = Transport::bind(SecretKey::generate(), local())
        .await
        .unwrap();
    let id = target.endpoint.id();
    let addr = target.address();
    let server = tokio::spawn(target.clone().serve(|_, data| Some(data)));
    for limit in [&origin.outbound, &target.inbound] {
        let permits = limit.try_acquire_many(MAX_CONNECTIONS as u32).unwrap();
        assert!(origin.request(id, addr, vec![1]).await.is_err());
        drop(permits);
    }
    assert_eq!(origin.request(id, addr, vec![2]).await.unwrap(), vec![2]);
    target.close().await;
    origin.close().await;
    server.await.unwrap();
}

#[tokio::test]
async fn invalid_frames_never_reach_the_handler() {
    let origin = Transport::bind(SecretKey::generate(), local())
        .await
        .unwrap();
    let target = Transport::bind(SecretKey::generate(), local())
        .await
        .unwrap();
    let id = target.endpoint.id();
    let addr = target.address();
    let calls = Arc::new(AtomicUsize::new(0));
    let hits = calls.clone();
    let server = tokio::spawn(target.clone().serve(move |_, request| {
        hits.fetch_add(1, Ordering::SeqCst);
        Some(request)
    }));
    timeout(HANDSHAKE, async {
        for size in [1, 0, u32::MAX, 42] {
            let peer = EndpointAddr::new(id).with_ip_addr(addr);
            let conn = origin.endpoint.connect(peer, ALPN).await.unwrap();
            let (mut send, mut recv) = conn.open_bi().await.unwrap();
            send.write_all(&size.to_be_bytes()).await.unwrap();
            send.write_all(b"{}").await.unwrap();
            send.finish().unwrap();
            assert!(read_frame(&mut recv).await.is_err());
        }
    })
    .await
    .unwrap();
    assert!(
        origin
            .request(id, addr, vec![0; MAX_FRAME + 1])
            .await
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        origin.request(id, addr, b"ok".to_vec()).await.unwrap(),
        b"ok"
    );
    target.close().await;
    origin.close().await;
    server.await.unwrap();
}

#[tokio::test]
async fn unknown_device_protocol_fails_before_the_application_sees_a_request() {
    let origin = Transport::bind(SecretKey::generate(), local())
        .await
        .unwrap();
    let target = Transport::bind(SecretKey::generate(), local())
        .await
        .unwrap();
    let peer = EndpointAddr::new(target.endpoint.id()).with_ip_addr(target.address());
    let calls = Arc::new(AtomicUsize::new(0));
    let hits = calls.clone();
    let server = tokio::spawn(target.clone().serve(move |_, payload| {
        hits.fetch_add(1, Ordering::SeqCst);
        Some(payload)
    }));

    // An HTTP v1 client says nothing about the paired device protocol.
    // Reject both an obsolete peer and an unknown future version.
    for version in [b"lil-code/device/1", b"lil-code/device/3"] {
        let connection = timeout(HANDSHAKE, origin.endpoint.connect(peer.clone(), version))
            .await
            .expect("the endpoint should reject the handshake");
        assert!(connection.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
    let reply = origin
        .request(target.endpoint.id(), target.address(), b"v2".to_vec())
        .await
        .unwrap();
    assert_eq!(reply, b"v2");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    target.close().await;
    origin.close().await;
    server.await.unwrap();
}
