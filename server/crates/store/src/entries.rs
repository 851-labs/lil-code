//! A position belongs to one entry for the life of a turn. Validate the
//! resulting set together, including records whose parents arrive later.
use crate::{Db, Error, Result, SqlResult, kinds};
use miso_protocol::{CompactionState, Entry, EntryContent, Role, ToolCall, ToolState, Turn};
use std::collections::BTreeSet;

const MAX_POSITION: u64 = 4096;
const MAX_OUTPUT: usize = 2 * 1024 * 1024;
const MAX_ACTIVITY: usize = 512 * 1024;

fn invalid() -> Error {
    Error::invalid("Invalid conversation entry")
}

pub(crate) fn running(entry: &Entry) -> bool {
    matches!(
        entry.kind,
        EntryContent::Tool {
            state: ToolState::Running,
            ..
        } | EntryContent::Compaction {
            state: CompactionState::Running
        }
    )
}

pub(crate) fn close(entry: &mut Entry) -> bool {
    match &mut entry.kind {
        EntryContent::Tool { state, .. } if *state == ToolState::Running => {
            *state = ToolState::Interrupted;
        }
        EntryContent::Compaction { state } if *state == CompactionState::Running => {
            *state = CompactionState::Completed;
        }
        _ => return false,
    }
    true
}

fn same_call(old: &ToolCall, new: &ToolCall) -> bool {
    match (old, new) {
        (ToolCall::Command { command: a, .. }, ToolCall::Command { command: b, .. }) => a == b,
        (
            ToolCall::Edit {
                path: a,
                created: x,
                ..
            },
            ToolCall::Edit {
                path: b,
                created: y,
                ..
            },
        ) => a == b && x == y,
        _ => old == new,
    }
}

fn replacement(old: &Entry, new: &Entry) -> bool {
    use EntryContent::*;
    if old.owner_id != new.owner_id
        || old.thread_id != new.thread_id
        || old.turn_id != new.turn_id
        || old.position != new.position
    {
        return false;
    }
    match (&old.kind, &new.kind) {
        (Message(a), Message(b)) => {
            a.role == Role::Assistant
                && a.role == b.role
                && (a.phase.is_none() || a.phase == b.phase)
                && b.text.starts_with(&a.text)
        }
        (
            Tool {
                state: ToolState::Running,
                call: a,
                ..
            },
            Tool { call: b, .. },
        ) => same_call(a, b),
        (
            Compaction {
                state: CompactionState::Running,
            },
            Compaction {
                state: CompactionState::Completed,
            },
        ) => true,
        (Plan { .. }, Plan { .. }) => true,
        _ => false,
    }
}

#[derive(Default)]
struct Limits {
    positions: BTreeSet<u64>,
    plan: bool,
    open: usize,
    activity: usize,
    bytes: usize,
    output: usize,
}

impl Limits {
    fn add(&mut self, entry: &Entry) -> Result<()> {
        if !(1..=MAX_POSITION).contains(&entry.position) || !self.positions.insert(entry.position) {
            return Err(invalid());
        }
        if let EntryContent::Message(message) = &entry.kind {
            if entry.position != 1 || message.role != Role::User {
                self.output += message.text.len();
            }
        } else {
            self.activity += 1;
            self.bytes += serde_json::to_vec(entry)?.len();
            match &entry.kind {
                EntryContent::Plan { .. } if std::mem::replace(&mut self.plan, true) => {
                    return Err(invalid());
                }
                EntryContent::Tool { state, output, .. } => {
                    if *state == ToolState::Running {
                        self.open += 1;
                        // Always leave room for the interrupted state.
                        self.bytes += 4;
                    }
                    if let Some(text) = output {
                        self.output += text.len();
                        self.bytes -= serde_json::to_vec(text)?.len();
                    }
                }
                EntryContent::Compaction {
                    state: CompactionState::Running,
                } => self.bytes += 2,
                _ => {}
            }
        }
        if self.open > 32
            || self.activity > 1024
            || self.bytes > MAX_ACTIVITY
            || self.output > MAX_OUTPUT
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Db {
    /// Allocate under the same profile lock as the preceding message save.
    pub fn next_position(&self, turn: &str) -> Result<u64> {
        let next: u32 = self
            .conn
            .query_row(
                "SELECT coalesce(max(position),0)+1 FROM entry WHERE turn_id=?",
                [turn],
                |r| r.get(0),
            )
            .safe()?;
        if u64::from(next) > MAX_POSITION {
            return Err(invalid());
        }
        Ok(u64::from(next))
    }

    /// Sign host-validated changes to one turn. Check a whole copied turn
    /// together so a fork only scans its entries once.
    pub fn save_entries(&self, entries: &[Entry]) -> Result<()> {
        let Some(first) = entries.first() else {
            return Ok(());
        };
        let turn = self.get(kinds::TURN, &first.turn_id)?;
        if turn.owner_id != self.id() {
            return Err(Error::forbidden());
        }
        if !turn.status.active() {
            for entry in entries {
                if running(entry) || self.find(kinds::ENTRY, &entry.entry_id)?.is_some() {
                    return Err(invalid());
                }
            }
        }
        self.check_entries(
            &first.turn_id,
            Some(&turn),
            &entries.iter().collect::<Vec<_>>(),
        )?;
        for entry in entries {
            self.put(kinds::ENTRY, &entry.entry_id, entry)?;
        }
        Ok(())
    }

    /// Finish open work in the transaction that ends a local turn.
    pub fn close_entries(&self, turn: &Turn) -> Result<()> {
        let mut query = self
            .conn
            .prepare(
                "SELECT body FROM entry WHERE turn_id=? AND json_extract(body,'$.state')='running'",
            )
            .safe()?;
        let mut open = query
            .query_map([&turn.turn_id], |row| crate::json_column::<Entry>(row, 0))
            .safe()?
            .collect::<rusqlite::Result<Vec<_>>>()
            .safe()?;
        for entry in &mut open {
            if !close(entry) {
                return Err(invalid());
            }
        }
        self.save_entries(&open)
    }

    pub(crate) fn check_entries(
        &self,
        id: &str,
        turn: Option<&Turn>,
        changes: &[&Entry],
    ) -> Result<()> {
        let mut limits = Limits::default();
        let mut changed = BTreeSet::new();
        for entry in changes {
            if let Some(old) = self.find(kinds::ENTRY, &entry.entry_id)?
                && !replacement(&old, entry)
            {
                return Err(invalid());
            }
            if entry.turn_id != id || !changed.insert(entry.entry_id.as_str()) {
                return Err(invalid());
            }
        }
        let mut expected = turn.map(|t| (t.owner_id.as_str(), t.thread_id.as_str()));
        for entry in changes {
            let links = (entry.owner_id.as_str(), entry.thread_id.as_str());
            if *expected.get_or_insert(links) != links {
                return Err(Error::forbidden());
            }
            limits.add(entry)?;
        }
        let mut query = self
            .conn
            .prepare("SELECT body FROM entry WHERE turn_id=?")
            .safe()?;
        let mut rows = query.query([id]).safe()?;
        while let Some(row) = rows.next().safe()? {
            let entry: Entry = crate::json_column(row, 0).safe()?;
            if expected
                .is_some_and(|(owner, thread)| owner != entry.owner_id || thread != entry.thread_id)
            {
                return Err(Error::forbidden());
            }
            if !changed.contains(entry.entry_id.as_str()) {
                limits.add(&entry)?;
            }
        }
        Ok(())
    }
}
