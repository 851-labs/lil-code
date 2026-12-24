//! Which conversation goes where. Pure, so the documented order can be tested
//! without a window: archived set aside, pins, sections, the rest by grouping,
//! archived last. A conversation appears once, and none is ever dropped.

use crate::ui::visible;
use lil_rune_core::{
    model::Thread,
    protocol::{Grouping, ProjectView, Sidebar},
};
use std::collections::{HashMap, HashSet};

/// A heading in the list and what it stands for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Pinned,
    Section(String),
    /// Everything not placed anywhere else.
    Rest,
    Project(Option<String>),
    Host(String),
    Archived,
}

impl Group {
    /// Stable across reloads, renames and reordering.
    pub fn key(&self) -> String {
        match self {
            Self::Pinned => "group-pinned".into(),
            Self::Section(id) => format!("group-section-{id}"),
            Self::Rest => "group-rest".into(),
            Self::Project(None) => "group-no-project".into(),
            Self::Project(Some(id)) => format!("group-project-{id}"),
            Self::Host(id) => format!("group-host-{id}"),
            Self::Archived => "group-archived".into(),
        }
    }

    /// Archived starts closed. Everything else starts open.
    pub fn starts_closed(&self) -> bool {
        matches!(self, Self::Archived)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub group: Group,
    pub title: String,
    /// Indexes into the conversation list.
    pub threads: Vec<usize>,
}

/// Put every conversation in exactly one block. `sidebar` is `None` for a
/// reader that can't see the shared organization.
pub fn arrange(
    threads: &[Thread],
    projects: &[ProjectView],
    sidebar: Option<&Sidebar>,
    device: &str,
) -> Vec<Block> {
    // The two reads can disagree for a moment. The conversation list decides
    // what exists and what's archived, the sidebar decides order.
    let mut open = HashMap::with_capacity(threads.len());
    let mut archived = vec![];
    let mut seen = HashSet::with_capacity(threads.len());
    for (index, thread) in threads.iter().enumerate() {
        if !seen.insert(thread.thread_id.as_str()) {
            continue;
        }
        if thread.archived {
            archived.push(index);
        } else {
            open.insert(thread.thread_id.as_str(), index);
        }
    }

    let mut blocks = vec![];
    let mut pinned = take(
        &mut open,
        sidebar.map_or(&[], |s| s.pinned_thread_ids.as_slice()),
    );
    let mut sections = vec![];
    for section in sidebar.map_or(&[][..], |s| &s.sections) {
        sections.push(Block {
            group: Group::Section(section.section_id.clone()),
            title: visible(&section.name),
            threads: take(&mut open, &section.thread_ids),
        });
    }
    let mut rest = vec![];
    for (index, thread) in threads.iter().enumerate() {
        // `remove` also skips the second copy of a repeated row.
        if open.get(thread.thread_id.as_str()) != Some(&index) {
            continue;
        }
        open.remove(thread.thread_id.as_str());
        if thread.pinned {
            pinned.push(index);
        } else {
            rest.push(index);
        }
    }

    if !pinned.is_empty() {
        blocks.push(Block {
            group: Group::Pinned,
            title: "Pinned".into(),
            threads: pinned,
        });
    }
    blocks.append(&mut sections);
    let grouping = sidebar.map_or(Grouping::None, |s| s.group_by);
    let (names, short) = (project_names(projects), device_names(threads, device));
    for index in rest {
        let thread = &threads[index];
        let group = match grouping {
            Grouping::None => Group::Rest,
            Grouping::Project => Group::Project(thread.project_id.clone()),
            Grouping::Host => Group::Host(thread.owner_id.clone()),
        };
        // Groups appear in the order of their most recent conversation.
        if let Some(block) = blocks.iter_mut().rev().find(|b| b.group == group) {
            block.threads.push(index);
            continue;
        }
        let title = match &group {
            Group::Project(None) => "No project".into(),
            Group::Project(Some(id)) => names
                .get(id.as_str())
                .map_or_else(|| "Unknown project".into(), |name| visible(name)),
            Group::Host(id) => short
                .get(id.as_str())
                .cloned()
                .unwrap_or_else(|| "Unknown computer".into()),
            _ => "Conversations".into(),
        };
        blocks.push(Block {
            group,
            title,
            threads: vec![index],
        });
    }
    if !archived.is_empty() {
        blocks.push(Block {
            group: Group::Archived,
            title: "Archived".into(),
            threads: archived,
        });
    }
    blocks
}

fn take(open: &mut HashMap<&str, usize>, ids: &[String]) -> Vec<usize> {
    ids.iter()
        .filter_map(|id| open.remove(id.as_str()))
        .collect()
}

fn project_names(projects: &[ProjectView]) -> HashMap<&str, &str> {
    projects
        .iter()
        .map(|p| (p.project_id.as_str(), p.name.as_str()))
        .collect()
}

/// The server knows devices only by ID, so others get a short one, long
/// enough to tell them apart.
fn device_names(threads: &[Thread], device: &str) -> HashMap<String, String> {
    let others: HashSet<&str> = threads
        .iter()
        .map(|t| t.owner_id.as_str())
        .filter(|id| *id != device)
        .collect();
    let mut names = HashMap::from([(device.to_owned(), "This computer".to_owned())]);
    for id in &others {
        let short = |id: &str, length: usize| id.chars().take(length).collect::<String>();
        let length = (6..id.chars().count()).find(|n| {
            others
                .iter()
                .all(|o| o == id || short(o, *n) != short(id, *n))
        });
        let name = length.map_or_else(|| (*id).to_owned(), |n| short(id, n));
        names.insert((*id).to_owned(), format!("Computer {name}"));
    }
    names
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Heading {
        key: String,
        group: Group,
        title: String,
        count: usize,
        /// `None` when it can't be closed, as while searching.
        closed: Option<bool>,
    },
    Thread {
        id: String,
        index: usize,
        group: Group,
        subtitle: String,
        /// Its place among rows with the same title, to tell them apart aloud.
        twin: Option<(usize, usize)>,
    },
}

impl Row {
    pub fn key(&self) -> &str {
        match self {
            Self::Heading { key, .. } => key,
            Self::Thread { id, .. } => id,
        }
    }
}

/// Flatten the blocks for drawing. A search looks at titles and projects, and
/// shows matches in closed groups too.
pub fn rows(
    blocks: &[Block],
    threads: &[Thread],
    projects: &[ProjectView],
    device: &str,
    flipped: &HashSet<Group>,
    search: &str,
) -> Vec<Row> {
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let (names, hosts) = (project_names(projects), device_names(threads, device));
    // A lone unsorted list needs no heading above it.
    let plain = blocks
        .iter()
        .all(|b| matches!(b.group, Group::Rest | Group::Archived));
    let mut rows = vec![];
    for block in blocks {
        let mut found = vec![];
        for index in &block.threads {
            let thread = &threads[*index];
            let project = thread
                .project_id
                .as_deref()
                .map(|id| names.get(id).copied().unwrap_or("Unknown project"));
            if !words.is_empty() {
                let text = format!("{} {}", thread.title, project.unwrap_or("")).to_lowercase();
                if !words.iter().all(|word| text.contains(word)) {
                    continue;
                }
            }
            let host = (thread.owner_id != device).then(|| hosts.get(&thread.owner_id));
            // The heading already says it when grouped by project or computer.
            let subtitle = [
                project.filter(|_| !matches!(block.group, Group::Project(_))),
                host.flatten()
                    .map(String::as_str)
                    .filter(|_| !matches!(block.group, Group::Host(_))),
            ];
            let subtitle: Vec<String> = subtitle.into_iter().flatten().map(visible).collect();
            found.push(Row::Thread {
                id: thread.thread_id.clone(),
                index: *index,
                group: block.group.clone(),
                subtitle: subtitle.join(" · "),
                twin: None,
            });
        }
        if !words.is_empty() && found.is_empty() {
            continue;
        }
        let closed = words
            .is_empty()
            .then(|| block.group.starts_closed() != flipped.contains(&block.group));
        if !(plain && block.group == Group::Rest) {
            rows.push(Row::Heading {
                key: block.group.key(),
                group: block.group.clone(),
                title: block.title.clone(),
                count: found.len(),
                closed,
            });
        }
        if closed != Some(true) {
            rows.append(&mut found);
        }
    }
    number_twins(&mut rows, threads);
    rows
}

fn number_twins(rows: &mut [Row], threads: &[Thread]) {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for row in &mut *rows {
        if let Row::Thread { index, twin, .. } = row {
            let count = seen.entry(&threads[*index].title).or_default();
            *count += 1;
            *twin = Some((*count, 0));
        }
    }
    for row in rows {
        if let Row::Thread { index, twin, .. } = row {
            let total = seen[threads[*index].title.as_str()];
            *twin = twin.filter(|_| total > 1).map(|(place, _)| (place, total));
        }
    }
}

/// The neighbor to place something before, one step up or down. `None` when
/// it's already at that end.
pub fn step(order: &[String], id: &str, up: bool) -> Option<Option<String>> {
    let at = order.iter().position(|other| other == id)?;
    if up {
        Some(Some(order.get(at.checked_sub(1)?)?.clone()))
    } else {
        order.get(at + 1)?;
        Some(order.get(at + 2).cloned())
    }
}

/// The neighbor for a drop beside `target`. `None` inside means the end. The
/// moved item can't be its own neighbor, so skip over it.
pub fn beside(order: &[String], moved: &str, target: &str, after: bool) -> Option<String> {
    let at = order.iter().position(|other| other == target)?;
    order
        .iter()
        .skip(at + usize::from(after))
        .find(|other| *other != moved)
        .cloned()
}
