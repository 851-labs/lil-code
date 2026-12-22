use lil_code_sessions::{Footprint, Limits, Manager, Refusal};
use std::{sync::Arc, time::Duration};
use tokio::time::advance;

const LIMITS: Limits = Limits {
    total: 3,
    idle: 2,
    idle_mib: 1024,
    reclaim_after: Duration::ZERO,
    timeout: Duration::from_secs(10),
};

#[tokio::test(start_paused = true)]
async fn recently_used_workers_survive_idle_pressure() {
    let sessions = Manager::new(LIMITS);
    sessions
        .reserve(1)
        .unwrap()
        .park("first", Footprint::new(1));
    sessions
        .reserve(2)
        .unwrap()
        .park("second", Footprint::new(1));
    let mut hot = sessions.reserve(1).unwrap();
    let value = hot.take().unwrap();
    hot.park(value, Footprint::new(1));
    sessions
        .reserve(3)
        .unwrap()
        .park("third", Footprint::new(1));
    assert_eq!(sessions.reserve(1).unwrap().take(), Some("first"));
    assert!(sessions.reserve(2).unwrap().take().is_none());
    assert_eq!(sessions.reserve(3).unwrap().take(), Some("third"));
}

#[tokio::test(start_paused = true)]
async fn timer_expires_only_idle_workers_and_never_keeps_the_profile_alive() {
    let workers = Manager::new(LIMITS);
    let witness = Arc::new(());
    workers
        .reserve(1)
        .unwrap()
        .park(witness.clone(), Footprint::new(1));
    advance(Duration::from_secs(5)).await;
    let held = workers.reserve(2).unwrap();
    workers
        .reserve(3)
        .unwrap()
        .park(witness.clone(), Footprint::new(1));
    assert_eq!(Arc::strong_count(&witness), 3);
    advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;
    assert_eq!(Arc::strong_count(&witness), 2);
    advance(Duration::from_secs(5)).await;
    assert!(workers.reserve(3).unwrap().take().is_none());
    assert_eq!(Arc::strong_count(&witness), 1);
    held.park(witness.clone(), Footprint::new(1));
    assert_eq!(Arc::strong_count(&witness), 2);
    drop(workers);
    assert_eq!(Arc::strong_count(&witness), 1);
}

#[tokio::test]
async fn reserve_precedes_launch_and_cancellation_never_recycles() {
    let pool = Manager::new(LIMITS);
    pool.reserve(1).unwrap().park("alive", Footprint::new(1));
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
    a.park("obsolete", Footprint::new(1));
    b.park("current", Footprint::new(1));
    assert!(pool.reserve(1).unwrap().take().is_none());
    let mut b = pool.reserve(2).unwrap();
    assert_eq!(b.take(), Some("current"));
    pool.reserve(3).unwrap().park("stale", Footprint::new(1));
    pool.invalidate();
    b.park("stale", Footprint::new(1));
    assert!(pool.reserve(2).unwrap().take().is_none());
    assert!(pool.reserve(3).unwrap().take().is_none());
    let c = pool.reserve(3).unwrap();
    pool.close();
    c.park("late", Footprint::new(1));
    pool.invalidate();
    assert!(matches!(pool.reserve(3), Err(Refusal::Closed)));
}

#[tokio::test]
async fn zero_budget_and_instant_expiry_never_retain_workers() {
    for limits in [
        Limits { idle: 0, ..LIMITS },
        Limits {
            idle_mib: 0,
            ..LIMITS
        },
        Limits {
            timeout: Duration::ZERO,
            ..LIMITS
        },
    ] {
        let pool = Manager::new(limits);
        pool.reserve(1).unwrap().park(42, Footprint::new(1));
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
    pool.reserve("old")
        .unwrap()
        .park(worker.clone(), Footprint::new(1));
    let _held = pool.reserve("held").unwrap();
    let _new = pool.reserve("new").unwrap();
    assert_eq!(Arc::strong_count(&worker), 1);
}

#[tokio::test]
async fn charge_shared_memory_once_and_evict_the_oldest_process() {
    let pool = Manager::new(Limits {
        total: 5,
        idle: 5,
        ..LIMITS
    });
    let shared = Footprint::new(512);
    pool.reserve(1).unwrap().park("old", Footprint::new(160));
    pool.reserve(2).unwrap().park("left", shared.clone());
    pool.reserve(3).unwrap().park("second", Footprint::new(160));
    pool.reserve(4).unwrap().park("right", shared);
    pool.reserve(5)
        .unwrap()
        .park("largest", Footprint::new(512));
    // 512 + 512 fits exactly. The first three entries are the least recent
    // prefix to retire before both latest processes fit.
    assert!(pool.reserve(1).unwrap().take().is_none());
    assert!(pool.reserve(3).unwrap().take().is_none());
    assert_eq!(pool.reserve(4).unwrap().take(), Some("right"));
    assert_eq!(pool.reserve(5).unwrap().take(), Some("largest"));
}

#[tokio::test]
async fn shared_siblings_fit_the_budget_but_separate_processes_do_not() {
    let pool = Manager::new(Limits {
        total: 4,
        idle: 4,
        ..LIMITS
    });
    let group = Footprint::new(512);
    pool.reserve(1).unwrap().park("sibling", group.clone());
    pool.reserve(2).unwrap().park("latest", group);
    pool.reserve(3)
        .unwrap()
        .park("different", Footprint::new(512));
    pool.reserve(4)
        .unwrap()
        .park("oversized", Footprint::new(1025));
    assert_eq!(pool.reserve(1).unwrap().take(), Some("sibling"));
    assert_eq!(pool.reserve(2).unwrap().take(), Some("latest"));
    assert_eq!(pool.reserve(3).unwrap().take(), Some("different"));
    assert!(pool.reserve(4).unwrap().take().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_burst_keeps_workers_hot_until_one_fixed_reclaim_deadline() {
    let pool = Manager::new(Limits {
        total: 4,
        idle: 4,
        reclaim_after: Duration::from_secs(2),
        ..LIMITS
    });
    for i in 0..4 {
        pool.reserve(i).unwrap().park(i, Footprint::new(512));
    }
    advance(Duration::from_millis(1_800)).await;
    for i in [2, 0, 3, 1] {
        let mut lease = pool.reserve(i).unwrap();
        assert_eq!(lease.take(), Some(i));
        lease.park(i, Footprint::new(512));
    }
    advance(Duration::from_millis(200)).await;
    tokio::task::yield_now().await;
    for i in [2, 0] {
        assert!(pool.reserve(i).unwrap().take().is_none());
    }
    for i in [3, 1] {
        assert_eq!(pool.reserve(i).unwrap().take(), Some(i));
    }
}

#[tokio::test(start_paused = true)]
async fn a_reclaim_timer_never_keeps_a_revoked_profile_alive() {
    let pool = Manager::new(Limits {
        reclaim_after: Duration::from_secs(2),
        ..LIMITS
    });
    let witness = Arc::new(());
    for i in 0..2 {
        pool.reserve(i)
            .unwrap()
            .park(witness.clone(), Footprint::new(640));
    }
    let mut active = pool.reserve(0).unwrap();
    let worker = active.take().unwrap();
    pool.invalidate();
    active.park(worker, Footprint::new(640));
    assert_eq!(Arc::strong_count(&witness), 1);
    pool.reserve(2)
        .unwrap()
        .park(witness.clone(), Footprint::new(640));
    drop(pool);
    assert_eq!(Arc::strong_count(&witness), 1);
}
