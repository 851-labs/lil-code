//! The folder tree. Each folder loads when it's opened, one at a time.

use super::{halt, ready};
use crate::{App, ui::visible};
use lil_rune_core::{
    Failure, Gate,
    model::Open,
    protocol::{EntryKind, ListFiles, methods::FILE_LIST},
};
use rune_kit::{TreeModel, natural_cmp};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, VecDeque};

/// The API has no pages. It lists up to 500 items, so ask for fewer first.
pub const FIRST: usize = 200;
pub const MOST: usize = 500;

/// The checkout's own folder.
pub const ROOT: &str = "";

#[derive(Deserialize)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub truncated: bool,
}

#[derive(Clone, PartialEq, Deserialize)]
pub struct Entry {
    pub path: String,
    pub kind: Open<EntryKind>,
    pub size: Option<u64>,
}

struct Folder {
    entries: Vec<Entry>,
    truncated: bool,
    limit: usize,
    loaded: bool,
    failure: Option<Failure>,
}

impl Default for Folder {
    fn default() -> Self {
        Self {
            entries: vec![],
            truncated: false,
            limit: FIRST,
            loaded: false,
            failure: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Folder,
    File(Option<u64>),
    /// Something newer than this build. Shown, never opened.
    Unknown,
    Loading,
    Empty,
    Failed,
    /// More exist and can be asked for.
    More,
    /// More exist and the API can't list them.
    Cut,
}

/// One row of the tree.
pub struct Node {
    pub name: String,
    pub path: String,
    pub kind: Kind,
}

impl Node {
    pub fn label(&self) -> &str {
        &self.name
    }
}

pub struct Browse {
    gate: Gate,
    queue: VecDeque<String>,
    folders: HashMap<String, Folder>,
    open: BTreeSet<String>,
    pub tree: TreeModel<Node>,
}

impl Default for Browse {
    fn default() -> Self {
        Self {
            gate: Gate::default(),
            queue: VecDeque::new(),
            folders: HashMap::new(),
            open: BTreeSet::new(),
            tree: TreeModel::new().key("files-tree"),
        }
    }
}

impl Browse {
    /// The checkout changed. Replies still on their way are dropped.
    pub fn reset(&mut self) {
        self.gate.reset();
        let gate = std::mem::take(&mut self.gate);
        *self = Self {
            gate,
            ..Self::default()
        };
    }

    pub fn untouched(&self) -> bool {
        self.folders.is_empty() && self.queue.is_empty()
    }

    pub fn busy(&self) -> bool {
        self.gate.busy()
    }

    /// Why the checkout itself can't be listed. A lost connection keeps an
    /// older listing on screen, but a refusal means it no longer applies.
    pub fn failure(&self) -> Option<&Failure> {
        let root = self.folders.get(ROOT)?;
        let failure = root.failure.as_ref()?;
        (!root.loaded || failure.code().is_some()).then_some(failure)
    }

    /// Whether the first listing arrived.
    pub fn loaded(&self) -> bool {
        self.folders.get(ROOT).is_some_and(|root| root.loaded)
    }

    /// Every folder seen so far, in order.
    pub fn known(&self) -> Vec<&str> {
        let entries = self.folders.values().flat_map(|folder| &folder.entries);
        let mut dirs: Vec<_> = entries
            .filter(|entry| entry.kind == Open::Known(EntryKind::Directory))
            .map(|entry| entry.path.as_str())
            .collect();
        dirs.sort_unstable();
        dirs
    }

    fn request(&mut self, dir: &str, first: bool) {
        self.queue.retain(|queued| queued != dir);
        if first {
            self.queue.push_front(dir.into());
        } else {
            self.queue.push_back(dir.into());
        }
    }

    /// The checkout, then every open folder whose parents are open too.
    fn visible(&self) -> Vec<String> {
        let shown = |dir: &str| {
            let mut parent = dir;
            while let Some((up, _)) = parent.rsplit_once('/') {
                if !self.open.contains(up) {
                    return false;
                }
                parent = up;
            }
            true
        };
        let mut dirs = vec![ROOT.to_owned()];
        dirs.extend(self.open.iter().filter(|dir| shown(dir)).cloned());
        dirs
    }

    fn forget(&mut self, dir: &str) {
        let inside = format!("{dir}/");
        self.folders
            .retain(|path, _| path != dir && !path.starts_with(&inside));
        self.open
            .retain(|path| path != dir && !path.starts_with(&inside));
    }

    /// The tree model can't remove rows, so build it again from the listings.
    fn rebuild(&mut self) {
        let cursor = self.tree.cursor().map(str::to_owned);
        // Rows like “Show more” give their place to what they brought.
        let place = cursor.as_ref().and_then(|id| {
            let (dir, _) = id.rsplit_once("//")?;
            let parent = (dir != ROOT).then_some(dir);
            let at = self.tree.children(parent).position(|row| row == id)?;
            Some((parent.map(str::to_owned), at))
        });
        let mut tree = TreeModel::new().key("files-tree");
        self.fill(&mut tree, ROOT);
        for dir in &self.open {
            tree.set_expanded(dir, true);
        }
        let instead = place.and_then(|(parent, at)| {
            let row = tree.children(parent.as_deref()).nth(at);
            row.map(str::to_owned)
        });
        if let Some(cursor) = cursor.filter(|id| tree.contains(id)).or(instead) {
            tree.select(&cursor);
        }
        self.tree = tree;
    }

    fn fill(&self, tree: &mut TreeModel<Node>, dir: &str) {
        let parent = (dir != ROOT).then_some(dir);
        let mut add = |tag: &str, name: String, kind: Kind| {
            // Server paths never hold an empty part, so this can't collide.
            let path = format!("{dir}//{tag}");
            let id = path.clone();
            tree.insert(parent, id, Node { name, path, kind });
        };
        let Some(folder) = self.folders.get(dir) else {
            return add("loading", "Loading…".into(), Kind::Loading);
        };
        if folder.failure.is_some() {
            add(
                "failed",
                "Couldn’t load this folder. Try again".into(),
                Kind::Failed,
            );
        } else if !folder.loaded {
            add("loading", "Loading…".into(), Kind::Loading);
        } else if folder.entries.is_empty() && !folder.truncated {
            add("empty", "Nothing to show".into(), Kind::Empty);
        }
        for entry in &folder.entries {
            let node = |kind| Node {
                name: visible(name(&entry.path)),
                path: entry.path.clone(),
                kind,
            };
            match entry.kind {
                Open::Known(EntryKind::Directory) => {
                    if tree.insert_branch(parent, entry.path.as_str(), node(Kind::Folder)) {
                        self.fill(tree, &entry.path);
                    }
                }
                Open::Known(EntryKind::File) => {
                    tree.insert(parent, entry.path.as_str(), node(Kind::File(entry.size)));
                }
                Open::Unknown(_) => {
                    tree.insert(parent, entry.path.as_str(), node(Kind::Unknown));
                }
            }
        }
        if folder.truncated {
            let (tag, words, kind) = if folder.limit < MOST && folder.entries.len() >= folder.limit
            {
                ("more", format!("Show up to {MOST} items"), Kind::More)
            } else {
                ("cut", "Some items aren’t shown".into(), Kind::Cut)
            };
            let path = format!("{dir}//{tag}");
            let id = path.clone();
            tree.insert(
                parent,
                id,
                Node {
                    name: words,
                    path,
                    kind,
                },
            );
        }
    }
}

/// The last part of a path.
pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// List the checkout and its open folders again.
pub fn reload(app: &mut App) {
    let browse = &mut app.features.files.browse;
    for dir in browse.visible() {
        if !browse.queue.contains(&dir) {
            browse.queue.push_back(dir);
        }
    }
    next(app);
}

pub fn toggled(app: &mut App, dir: &str, open: bool) {
    let browse = &mut app.features.files.browse;
    if open {
        browse.open.insert(dir.into());
        browse.request(dir, true);
        next(app);
    } else {
        browse.open.remove(dir);
    }
}

/// A row that isn't a folder was pressed.
pub fn pressed(app: &mut App, id: &str) {
    let Some(node) = app.features.files.browse.tree.get(id) else {
        return;
    };
    let dir = id.rsplit_once("//").map_or(ROOT, |(dir, _)| dir).to_owned();
    match node.kind {
        Kind::File(size) => super::doc::open(app, id.to_owned(), size, None),
        Kind::More | Kind::Failed => {
            let more = node.kind == Kind::More;
            let browse = &mut app.features.files.browse;
            if let Some(folder) = browse.folders.get_mut(&dir).filter(|_| more) {
                folder.limit = MOST;
            }
            browse.request(&dir, true);
            next(app);
        }
        _ => {}
    }
}

fn next(app: &mut App) {
    if !ready(app) {
        return;
    }
    let state = &mut app.features.files;
    let Some(checkout) = state.checkout.clone() else {
        return;
    };
    if state.browse.gate.busy() {
        return;
    }
    let Some(dir) = state.browse.queue.pop_front() else {
        return;
    };
    let Some(ticket) = state.browse.gate.begin() else {
        return;
    };
    let limit = state.browse.folders.entry(dir.clone()).or_default().limit;
    let input = ListFiles {
        project_id: checkout.project.clone(),
        thread_id: checkout.thread,
        path: (dir != ROOT).then(|| dir.clone()),
        limit: Some(limit),
    };
    app.load(
        FILE_LIST,
        input,
        Some(&checkout.project),
        move |app, result| {
            let browse = &mut app.features.files.browse;
            if browse.gate.finish(ticket).is_some() {
                listed(app, &dir, result);
            }
        },
    );
}

fn listed(app: &mut App, dir: &str, result: Result<Listing, Failure>) {
    let browse = &mut app.features.files.browse;
    match result {
        Ok(mut listing) => {
            listing.entries.sort_by(|a, b| {
                let folder = |e: &Entry| e.kind != Open::Known(EntryKind::Directory);
                folder(a)
                    .cmp(&folder(b))
                    .then_with(|| natural_cmp(name(&a.path), name(&b.path)))
            });
            let folder = browse.folders.entry(dir.into()).or_default();
            let same = folder.loaded
                && folder.failure.is_none()
                && folder.truncated == listing.truncated
                && folder.entries == listing.entries;
            folder.entries = listing.entries;
            folder.truncated = listing.truncated;
            folder.loaded = true;
            folder.failure = None;
            if !same {
                browse.rebuild();
            }
        }
        Err(failure) => {
            // A folder that went away disappears with its parent's listing.
            if dir != ROOT && failure.is("not_found") {
                browse.forget(dir);
                browse.request(dir.rsplit_once('/').map_or(ROOT, |(up, _)| up), false);
            } else {
                let folder = browse.folders.entry(dir.into()).or_default();
                folder.failure = Some(failure.clone());
            }
            browse.rebuild();
            if failure.code().is_none() || halt(app, &failure) {
                app.features.files.browse.queue.clear();
                return;
            }
        }
    }
    next(app);
}
