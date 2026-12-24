//! What the open conversation holds. Pages merge by turn, so a refresh of the
//! newest page never loses or repeats earlier messages.

use super::{activity::Recorded, ask::Remote};
use lil_rune_core::model::{Activity, Approval, Item, Kept, Snapshot, Thread, Turn};
use lil_rune_core::protocol::HistoryOrigin;
use std::collections::{HashMap, HashSet};

pub struct Chat {
    pub seq: i64,
    pub thread: Thread,
    /// Oldest first.
    pub turns: Vec<Turn>,
    /// By turn, then position.
    pub items: Vec<Item>,
    pub pending: Vec<Approval>,
    /// Where the next earlier page starts. `None` at the beginning.
    pub before: Option<u64>,
    /// The revision at which each turn was first seen finished. Activity read
    /// before that may be missing its end.
    pub settled: HashMap<String, i64>,
}

impl Chat {
    pub fn new(page: Snapshot) -> Self {
        let mut chat = Self {
            seq: page.seq,
            thread: page.thread,
            turns: page.turns,
            items: page.items,
            pending: page.pending,
            before: page.before,
            settled: HashMap::new(),
        };
        chat.tidy();
        chat
    }

    /// Take the newest page. Returns false for one older than what's shown.
    pub fn refresh(&mut self, page: Snapshot) -> bool {
        if page.seq < self.seq {
            return false;
        }
        let first = page.turns.iter().map(|t| t.number).min();
        let last = self.turns.iter().map(|t| t.number).max();
        // Keep earlier pages only if nothing is missing in between.
        let joined = matches!((first, last), (Some(first), Some(last)) if last + 1 >= first);
        let first = first.unwrap_or(0);
        let kept: Vec<Turn> = self
            .turns
            .drain(..)
            .filter(|turn| joined && turn.number < first)
            .collect();
        let ids: HashSet<&str> = kept.iter().map(|t| t.turn_id.as_str()).collect();
        self.items
            .retain(|item| ids.contains(item.turn_id.as_str()));
        if kept.is_empty() {
            self.before = page.before;
        }
        self.seq = page.seq;
        self.thread = page.thread;
        self.pending = page.pending;
        self.turns = kept;
        self.turns.extend(page.turns);
        self.items.extend(page.items);
        self.tidy();
        true
    }

    /// Add the page before `asked`. What's already shown is newer, so it wins.
    pub fn prepend(&mut self, asked: u64, page: Snapshot) -> bool {
        if self.before != Some(asked) {
            return false;
        }
        let shown: HashSet<String> = self.turns.iter().map(|t| t.turn_id.clone()).collect();
        self.turns
            .extend(page.turns.into_iter().filter(|t| t.number < asked));
        self.items.extend(
            page.items
                .into_iter()
                .filter(|item| !shown.contains(&item.turn_id)),
        );
        // A cursor that doesn't move would ask for the same page forever.
        self.before = page.before.filter(|before| *before < asked);
        self.tidy();
        true
    }

    fn tidy(&mut self) {
        let mut seen = HashSet::new();
        self.turns.retain(|t| seen.insert(t.turn_id.clone()));
        self.turns.sort_by_key(|t| t.number);
        let order: HashMap<&str, usize> = self
            .turns
            .iter()
            .enumerate()
            .map(|(i, t)| (t.turn_id.as_str(), i))
            .collect();
        let mut seen = HashSet::new();
        self.items.retain(|item| seen.insert(item.item_id.clone()));
        self.items.sort_by_key(|item| {
            let turn = order.get(item.turn_id.as_str()).copied();
            (turn.unwrap_or(usize::MAX), item.position)
        });
        for turn in &self.turns {
            if turn.status.activity() == Activity::Finished {
                let seq = self.seq;
                self.settled.entry(turn.turn_id.clone()).or_insert(seq);
            } else {
                self.settled.remove(&turn.turn_id);
            }
        }
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|item| item.item_id == id)
    }

    pub fn turn(&self, id: &str) -> Option<&Turn> {
        self.turns.iter().find(|turn| turn.turn_id == id)
    }

    /// Whether work may still be happening. An unknown status counts.
    pub fn active(&self) -> bool {
        self.thread.status.activity() != Activity::Finished
    }

    pub fn origin(&self) -> Option<&HistoryOrigin> {
        self.thread.origin.as_ref().and_then(Kept::known)
    }

    /// The agent's words in one turn, as Markdown.
    pub fn answer(&self, turn_id: &str) -> String {
        let parts: Vec<&str> = self
            .items
            .iter()
            .filter(|item| item.turn_id == turn_id && item.role == "assistant")
            .map(|item| item.text.trim())
            .filter(|text| !text.is_empty())
            .collect();
        parts.join("\n\n")
    }
}

/// One keyed line of the list. Rows hold IDs, never positions, so the list
/// can grow at either end without moving what's being read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Earlier,
    Item(String),
    /// Plan and tools of a turn.
    Activity(String),
    /// How a turn ended and what to do with it.
    End(String),
    /// Where this conversation left the one it came from.
    Branch,
    Approval(String),
    Question,
    /// Requests on the device that runs this conversation.
    Remote,
}

impl Row {
    pub fn key(&self) -> String {
        match self {
            Self::Earlier => "earlier".into(),
            Self::Item(id) => format!("item-{id}"),
            Self::Activity(id) => format!("activity-{id}"),
            Self::End(id) => format!("end-{id}"),
            Self::Branch => "branch".into(),
            Self::Approval(id) => format!("approval-{id}"),
            Self::Question => "question".into(),
            Self::Remote => "remote".into(),
        }
    }
}

pub fn rows(chat: &Chat, activity: &HashMap<String, Recorded>, remote: &Remote) -> Vec<Row> {
    let mut rows = vec![];
    if chat.before.is_some() {
        rows.push(Row::Earlier);
    }
    let mut said: HashMap<&str, Vec<&Item>> = HashMap::new();
    for item in &chat.items {
        said.entry(&item.turn_id).or_default().push(item);
    }
    for turn in &chat.turns {
        let id = &turn.turn_id;
        let items = said.remove(id.as_str()).unwrap_or_default();
        // Activity has no position among the messages. Put it between the
        // prompt that caused it and what came of it.
        let prompt = items.iter().take_while(|i| i.role == "user").count();
        let (asked, came) = items.split_at(prompt);
        rows.extend(asked.iter().map(|i| Row::Item(i.item_id.clone())));
        if activity.get(id).is_some_and(Recorded::shows) {
            rows.push(Row::Activity(id.clone()));
        }
        rows.extend(came.iter().map(|i| Row::Item(i.item_id.clone())));
        if turn.status.activity() != Activity::Active {
            rows.push(Row::End(id.clone()));
        }
        if chat
            .origin()
            .is_some_and(|origin| origin.inherited_turns == turn.number)
        {
            rows.push(Row::Branch);
        }
    }
    rows.extend(
        chat.pending
            .iter()
            .map(|a| Row::Approval(a.approval_id.clone())),
    );
    if activity
        .get(&chat.thread.turn_id)
        .is_some_and(|recorded| recorded.pending.is_some())
    {
        rows.push(Row::Question);
    }
    if remote.shows() {
        rows.extend(
            remote
                .pending
                .iter()
                .flatten()
                .map(|a| Row::Approval(a.approval_id.clone())),
        );
        rows.push(Row::Remote);
    }
    rows
}
