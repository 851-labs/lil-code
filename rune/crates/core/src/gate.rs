//! One read at a time per resource. A change that arrives during a read
//! schedules exactly one more. Late replies from an older subject are dropped.

#[derive(Debug, Default, Clone)]
pub struct Gate {
    epoch: u64,
    busy: bool,
    again: bool,
}

impl Gate {
    /// Ask to read. `Some(ticket)` means start now. `None` means the read in
    /// flight will be followed by one more.
    pub fn begin(&mut self) -> Option<u64> {
        if self.busy {
            self.again = true;
            return None;
        }
        self.busy = true;
        Some(self.epoch)
    }

    /// Finish the read. `None` means the reply is stale and must be ignored.
    /// `Some(true)` means read once more.
    pub fn finish(&mut self, ticket: u64) -> Option<bool> {
        if ticket != self.epoch {
            return None;
        }
        self.busy = false;
        Some(std::mem::take(&mut self.again))
    }

    /// The subject changed (another thread, grant or server).
    pub fn reset(&mut self) {
        *self = Self {
            epoch: self.epoch + 1,
            ..Self::default()
        };
    }

    pub fn busy(&self) -> bool {
        self.busy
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
}
