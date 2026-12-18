//! Only available to the process embedding the server. No HTTP grant can
//! stop a service or gain access to its local service manager.
use super::Control;
use anyhow::{Result, anyhow, ensure};
use lil_code_protocol::Thread;

impl Control {
    /// Serialize idle shutdown with dispatch. An accepted turn has a durable
    /// running record before the dispatch lock is released. A joining device
    /// may drop that lock across I/O, so also check the pairing reservation.
    pub fn stop_if_idle(&self) -> Result<bool> {
        let app = self.0.upgrade().ok_or_else(|| anyhow!("Server stopped"))?;
        // The service manager waits only five seconds for an answer. Never
        // queue a stop behind a long checkout operation that may outlive it.
        let db = match app.db.try_lock() {
            Ok(db) => db,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(false),
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(anyhow!("Profile unavailable"));
            }
        };
        ensure!(!app.shutdown.is_cancelled(), "Server stopping");
        let Ok(_pairing) = app.pairing.try_lock() else {
            return Ok(false);
        };
        let Ok(_dispatch) = app.dispatches.try_write() else {
            return Ok(false);
        };
        if app.terminals.running()
            || !app.running.lock().is_ok_and(|jobs| jobs.is_empty())
            || db
                .list::<Thread>("thread")
                .map_err(|_| anyhow!("Could not verify active work"))?
                .iter()
                .any(|t| t.owner_id == db.id() && t.status.active())
        {
            return Ok(false);
        }
        // Dispatch checks this while holding the same database lock.
        app.shutdown.cancel();
        Ok(true)
    }
}

#[tokio::test]
async fn service_stop_is_atomic_with_server_work() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let (_router, token, control) = crate::open(
        &dir.path().join("profile"),
        "service-test-only",
        Default::default(),
        None,
        false,
    )
    .await
    .unwrap();
    let app = control.0.upgrade().unwrap();
    let owner = *blake3::hash(token.as_bytes()).as_bytes();
    {
        let _checkout_operation = app.lock().unwrap();
        assert!(!control.stop_if_idle().unwrap());
        assert!(!app.shutdown.is_cancelled());
    }
    {
        let _pairing = app.pairing.lock().unwrap();
        assert!(!control.stop_if_idle().unwrap());
    }
    {
        let _request = app.dispatches.read().unwrap();
        assert!(!control.stop_if_idle().unwrap());
    }
    app.running
        .lock()
        .unwrap()
        .insert("turn".into(), Default::default());
    assert!(!control.stop_if_idle().unwrap());
    assert!(app.execute(owner, "server.hello", json!({})).is_ok());
    app.running.lock().unwrap().clear();
    assert!(control.stop_if_idle().unwrap());
    let mutation = app.execute(
        owner,
        "preferences.set",
        json!({"requestId":"late","key":"theme","value":"dark"}),
    );
    assert_eq!(mutation.unwrap_err().code, "stopping");
}
