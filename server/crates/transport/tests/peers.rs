//! Exercise the same two-device interface used by the runtime.

use iroh::SecretKey;
use lil_code_transport::Transport;
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::time::timeout;

const TEST_TIMEOUT: Duration = Duration::from_secs(10);

fn local() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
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
    timeout(TEST_TIMEOUT, task).await.unwrap().unwrap();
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
    let endpoint = timeout(TEST_TIMEOUT, restart).await.unwrap().unwrap();
    assert_eq!(endpoint.address(), addr);
    // Persistent contention must fail without choosing a different port.
    let other = Transport::bind(SecretKey::generate(), addr);
    assert!(timeout(TEST_TIMEOUT, other).await.unwrap().is_err());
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
        timeout(TEST_TIMEOUT, server).await.unwrap().unwrap();
        drop(target);
    }
    origin.close().await;
}
