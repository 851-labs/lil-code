//! One read at a time per resource. A change that arrives during a read
//! schedules exactly one more. Late replies from an older subject are dropped.

use std::sync::atomic::{AtomicU64, Ordering};

/// Tickets are never reused, so a reply can't match a gate made since.
static TICKETS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default, Clone)]
pub struct Gate {
    reading: Option<u64>,
    again: bool,
}

impl Gate {
    /// Ask to read. `Some(ticket)` means start now. `None` means the read in
    /// flight will be followed by one more.
    pub fn begin(&mut self) -> Option<u64> {
        if self.reading.is_some() {
            self.again = true;
            return None;
        }
        self.reading = Some(TICKETS.fetch_add(1, Ordering::Relaxed));
        self.reading
    }

    /// Finish the read. `None` means the reply is stale and must be ignored.
    /// `Some(true)` means read once more.
    pub fn finish(&mut self, ticket: u64) -> Option<bool> {
        self.reading.take_if(|reading| *reading == ticket)?;
        Some(std::mem::take(&mut self.again))
    }

    /// The subject changed (another thread, grant or server).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn busy(&self) -> bool {
        self.reading.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_during_a_read_causes_one_more_read() {
        let mut gate = Gate::default();
        let ticket = gate.begin().unwrap();
        assert!(gate.begin().is_none() && gate.begin().is_none());
        assert_eq!(gate.finish(ticket), Some(true));
        let ticket = gate.begin().unwrap();
        assert_eq!(gate.finish(ticket), Some(false));
    }

    #[test]
    fn a_late_reply_cannot_overwrite_a_new_selection() {
        let mut gate = Gate::default();
        let old = gate.begin().unwrap();
        gate.reset();
        let new = gate.begin().unwrap();
        assert_eq!(gate.finish(old), None);
        assert_eq!(gate.finish(new), Some(false));
    }
    #[test]
    fn a_new_gate_never_takes_an_old_reply() {
        let old = Gate::default().begin().unwrap();
        let mut gate = Gate::default();
        let new = gate.begin().unwrap();
        assert_eq!(gate.finish(old), None);
        assert_eq!(gate.finish(new), Some(false));
    }
}
