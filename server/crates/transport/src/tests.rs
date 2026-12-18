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
async fn authenticated_roundtrip_and_rejection() {
    let a = SecretKey::generate();
    let b = SecretKey::generate();
    let a_id = a.public();
    let b_id = b.public();
    let origin = Transport::bind(a, local()).await.unwrap();
    let target = Transport::bind(b, local()).await.unwrap();
    let addr = target.address();
    let seen = Arc::new(AtomicUsize::new(0));
    let hits = seen.clone();
    let task = tokio::spawn(target.clone().serve(move |sender, request| {
        hits.fetch_add(1, Ordering::SeqCst);
        if sender != a_id || request == b"refuse" {
            return None;
        }
        Some(request)
    }));

    let data = vec![0x5a; 2 * 1024 * 1024];
    assert_eq!(
        origin.request(b_id, addr, data.clone()).await.unwrap(),
        data
    );
    assert!(
        origin
            .request(b_id, addr, b"refuse".to_vec())
            .await
            .is_err()
    );
    assert!(
        origin
            .request(b_id, addr, vec![0; MAX_FRAME + 1])
            .await
            .is_err()
    );
    let stranger = SecretKey::generate().public();
    assert!(
        origin
            .request(stranger, addr, b"never delivered".to_vec())
            .await
            .is_err()
    );
    assert_eq!(seen.load(Ordering::SeqCst), 2);
    target.close().await;
    origin.close().await;
    timeout(HANDSHAKE, task).await.unwrap().unwrap();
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
async fn restarting_waits_briefly_for_the_exact_peer_port() {
    // Hold the previous port until the new listener has started to bind.
    let old = std::net::UdpSocket::bind(local()).unwrap();
    let addr = old.local_addr().unwrap();
    let restart = Transport::bind(SecretKey::generate(), addr);
    tokio::pin!(restart);
    assert!(
        timeout(Duration::from_millis(30), &mut restart)
            .await
            .is_err()
    );
    drop(old);
    let endpoint = timeout(HANDSHAKE, restart).await.unwrap().unwrap();
    assert_eq!(endpoint.address(), addr);
    // Persistent contention must fail without choosing a different port.
    let other = Transport::bind(SecretKey::generate(), addr);
    assert!(timeout(HANDSHAKE, other).await.unwrap().is_err());
    endpoint.close().await;
}

#[tokio::test]
async fn pinned_device_can_reconnect_after_restart() {
    let key = SecretKey::generate();
    let peer = key.public();
    let origin = Transport::bind(SecretKey::generate(), local())
        .await
        .unwrap();
    let mut addr = local();
    for nonce in [1, 2] {
        let target = Transport::bind(key.clone(), addr).await.unwrap();
        addr = target.address();
        let server = tokio::spawn(target.clone().serve(|_, data| Some(data)));
        assert_eq!(
            origin.request(peer, addr, vec![nonce]).await.unwrap(),
            vec![nonce]
        );
        target.close().await;
        server.await.unwrap();
        drop(target);
    }
    origin.close().await;
}
