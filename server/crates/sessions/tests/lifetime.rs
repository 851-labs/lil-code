use lil_code_sessions::{Limits, Manager, Refusal};
use std::{sync::Arc, time::Duration};
use tokio::time::advance;

const LIMITS: Limits = Limits {
    total: 3,
    idle: 2,
    timeout: Duration::from_secs(10),
};

#[tokio::test(start_paused = true)]
async fn recently_used_workers_survive_idle_pressure() {
    let sessions = Manager::new(LIMITS);
    sessions.reserve(1).unwrap().park("first");
    sessions.reserve(2).unwrap().park("second");
    let mut hot = sessions.reserve(1).unwrap();
    let value = hot.take().unwrap();
    hot.park(value);
    sessions.reserve(3).unwrap().park("third");
    assert_eq!(sessions.reserve(1).unwrap().take(), Some("first"));
    assert!(sessions.reserve(2).unwrap().take().is_none());
    assert_eq!(sessions.reserve(3).unwrap().take(), Some("third"));
}

#[tokio::test(start_paused = true)]
async fn timer_expires_only_idle_workers_and_never_keeps_the_profile_alive() {
    let workers = Manager::new(LIMITS);
    let witness = Arc::new(());
    workers.reserve(1).unwrap().park(witness.clone());
    advance(Duration::from_secs(5)).await;
    let held = workers.reserve(2).unwrap();
    workers.reserve(3).unwrap().park(witness.clone());
    assert_eq!(Arc::strong_count(&witness), 3);
    advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;
    assert_eq!(Arc::strong_count(&witness), 2);
    advance(Duration::from_secs(5)).await;
    assert!(workers.reserve(3).unwrap().take().is_none());
    assert_eq!(Arc::strong_count(&witness), 1);
    held.park(witness.clone());
    assert_eq!(Arc::strong_count(&witness), 2);
    drop(workers);
    assert_eq!(Arc::strong_count(&witness), 1);
}

#[tokio::test]
async fn reserve_precedes_launch_and_cancellation_never_recycles() {
    let pool = Manager::new(LIMITS);
    pool.reserve(1).unwrap().park("alive");
    let first = pool.reserve(1).unwrap();
    assert!(matches!(pool.reserve(1), Err(Refusal::Busy)));
    let _second = pool.reserve(2).unwrap();
    let _third = pool.reserve(3).unwrap();
    assert!(matches!(pool.reserve(4), Err(Refusal::Full)));
    drop(first);
    assert_eq!(pool.reserve(1).unwrap().take(), None);
    assert!(pool.reserve(4).is_ok());
}

#[tokio::test]
async fn invalidation_blocks_racing_returns_and_shutdown_is_final() {
    let pool = Manager::new(LIMITS);
    let a = pool.reserve(1).unwrap();
    let b = pool.reserve(2).unwrap();
    pool.retire(&1);
    a.park("obsolete");
    b.park("current");
    assert!(pool.reserve(1).unwrap().take().is_none());
    let mut b = pool.reserve(2).unwrap();
    assert_eq!(b.take(), Some("current"));
    pool.reserve(3).unwrap().park("stale");
    pool.invalidate();
    b.park("stale");
    assert!(pool.reserve(2).unwrap().take().is_none());
    assert!(pool.reserve(3).unwrap().take().is_none());
    let c = pool.reserve(3).unwrap();
    pool.close();
    c.park("late");
    pool.invalidate();
    assert!(matches!(pool.reserve(3), Err(Refusal::Closed)));
}

#[tokio::test]
async fn zero_budget_and_instant_expiry_never_retain_workers() {
    for limits in [
        Limits { idle: 0, ..LIMITS },
        Limits {
            timeout: Duration::ZERO,
            ..LIMITS
        },
    ] {
        let pool = Manager::new(limits);
        pool.reserve(1).unwrap().park(42);
        assert!(pool.reserve(1).unwrap().take().is_none());
    }
}

#[tokio::test]
async fn total_capacity_evicts_before_starting_new_work() {
    let pool = Manager::new(Limits {
        total: 2,
        idle: 5,
        ..LIMITS
    });
    let worker = Arc::new(());
    pool.reserve("old").unwrap().park(worker.clone());
    let _held = pool.reserve("held").unwrap();
    let _new = pool.reserve("new").unwrap();
    assert_eq!(Arc::strong_count(&worker), 1);
}
