//! Test-only failures for exercising rollback at the server boundary.
//! The triggers are temporary and affect one connection.

use crate::{Db, Result, SqlResult};

/// Inject a failure into an isolated test profile without exposing its SQL handle.
pub trait Faults {
    /// Reject inserts of ordinary receipts on this connection.
    fn fail_receipt_writes(&self, fail: bool) -> Result<()>;
    /// Reject completion of a previously reserved receipt.
    fn fail_receipt_completion(&self) -> Result<()>;
    /// Fail when deleting the last thread binding for a checkout.
    fn fail_checkout_removal(&self, fail: bool) -> Result<()>;
    /// Reject inserts of task history rows on this connection.
    fn fail_task_run_writes(&self, fail: bool) -> Result<()>;
}

// Abort real SQLite writes on one connection. Leave the surrounding
// transaction and the caller's normal error handling intact.
impl Faults for Db {
    fn fail_receipt_writes(&self, fail: bool) -> Result<()> {
        let sql = if fail {
            "CREATE TEMP TRIGGER fail_receipt BEFORE INSERT ON receipts
             BEGIN SELECT RAISE(ABORT, 'simulated receipt failure'); END;"
        } else {
            "DROP TRIGGER fail_receipt"
        };
        self.conn.execute_batch(sql).safe()
    }

    fn fail_receipt_completion(&self) -> Result<()> {
        self.conn
            .execute_batch(
                "CREATE TEMP TRIGGER fail_completion BEFORE UPDATE ON receipts
             BEGIN SELECT RAISE(ABORT, 'simulated receipt completion failure'); END;",
            )
            .safe()
    }

    fn fail_checkout_removal(&self, fail: bool) -> Result<()> {
        let sql = if fail {
            "CREATE TEMP TRIGGER fail_checkout_removal BEFORE UPDATE OF path ON thread_binding
             WHEN new.path IS NULL AND
                  (SELECT COUNT(*) FROM thread_binding WHERE path=old.path)=1
             BEGIN SELECT RAISE(ABORT, 'simulated checkout removal failure'); END;"
        } else {
            "DROP TRIGGER fail_checkout_removal"
        };
        self.conn.execute_batch(sql).safe()
    }

    fn fail_task_run_writes(&self, fail: bool) -> Result<()> {
        let sql = if fail {
            "CREATE TEMP TRIGGER fail_run BEFORE INSERT ON task_run
             BEGIN SELECT RAISE(ABORT, 'simulated task history failure'); END;"
        } else {
            "DROP TRIGGER fail_run"
        };
        self.conn.execute_batch(sql).safe()
    }
}
