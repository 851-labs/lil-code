//! Find lines holding literal text, exactly as `file.search` defines it:
//! case-sensitive, on one line, up to 256 bytes. The server doesn't search
//! by name.

use super::{Timer, arm, halt, ready};
use crate::{App, ui::visible};
use lil_rune_core::{
    Failure, Gate,
    protocol::{SearchFiles, methods::FILE_SEARCH},
};
use rune::TextEdit;
use rune_kit::{SelectState, TreeModel};
use serde::Deserialize;
use std::time::Duration;

/// Long enough to skip most keystrokes, short enough to feel immediate.
const PAUSE: Duration = Duration::from_millis(250);
/// The most the API returns.
const LIMIT: usize = 100;
const LONGEST: usize = 256;

#[derive(Deserialize)]
struct Matches {
    matches: Vec<Match>,
    truncated: bool,
}

#[derive(Deserialize)]
struct Match {
    path: String,
    line: usize,
    column: usize,
    preview: String,
}

/// Where a match is, for putting the caret there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    /// One-based.
    pub line: usize,
    /// One-based, in characters.
    pub column: usize,
    /// Characters to select.
    pub length: usize,
}

/// A file with matches, or one of its lines.
pub struct Hit {
    /// For a file, its name and then its folder.
    pub label: String,
    pub path: String,
    pub spot: Option<Spot>,
}

impl Hit {
    pub fn label(&self) -> &str {
        &self.label
    }
}

/// The answer on screen.
pub struct Found {
    pub query: String,
    pub count: usize,
    pub truncated: bool,
}

pub struct Search {
    pub edit: TextEdit,
    /// Where to look. The whole checkout when it's not set.
    pub folder: Option<String>,
    pub menu: SelectState,
    gate: Gate,
    timer: Option<Timer>,
    pub found: Option<Found>,
    pub failure: Option<Failure>,
    pub hits: TreeModel<Hit>,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            edit: TextEdit::new(""),
            folder: None,
            menu: SelectState::default(),
            gate: Gate::default(),
            timer: None,
            found: None,
            failure: None,
            hits: TreeModel::new().key("files-hits"),
        }
    }
}

impl Search {
    pub fn reset(&mut self) {
        self.gate.reset();
        let gate = std::mem::take(&mut self.gate);
        *self = Self {
            gate,
            ..Self::default()
        };
    }

    /// The question without its answer.
    pub fn asked(&self) -> Self {
        // A new field, with the caret at the end.
        let mut edit = TextEdit::new(self.edit.text.clone());
        edit.focus = edit.text.len();
        edit.anchor = edit.focus;
        Self {
            edit,
            folder: self.folder.clone(),
            ..Self::default()
        }
    }

    /// Whether results replace the tree.
    pub fn active(&self) -> bool {
        !self.edit.text.trim().is_empty()
    }

    pub fn busy(&self) -> bool {
        self.timer.is_some() || self.gate.busy()
    }
}

/// Look only in this folder, or everywhere.
pub fn within(app: &mut App, folder: Option<String>) {
    let search = &mut app.features.files.search;
    if search.folder != folder {
        search.folder = folder;
        // The old results came from somewhere else.
        search.found = None;
        search.hits.clear();
        run(app);
    }
}

/// The query changed.
pub fn edited(app: &mut App) {
    let search = &mut app.features.files.search;
    search.failure = None;
    if !search.active() {
        search.timer = None;
        search.found = None;
        search.hits.clear();
        return;
    }
    if search.edit.text.len() > LONGEST {
        search.timer = None;
        search.found = None;
        search.hits.clear();
        search.failure = Some(Failure::Invalid(
            "Search for up to 256 bytes of text.".into(),
        ));
        return;
    }
    arm(app, |state| &mut state.search.timer, PAUSE, run);
}

/// The project changed, so a shown answer may be out of date.
pub fn again(app: &mut App) {
    let search = &app.features.files.search;
    // A pause in typing ends in a search anyway. One that already runs may have
    // read the old files, so `run` makes it search once more.
    if search.active() && search.edit.text.len() <= LONGEST && search.timer.is_none() {
        run(app);
    }
}

pub fn run(app: &mut App) {
    if !ready(app) {
        return;
    }
    let state = &mut app.features.files;
    let Some(checkout) = state.checkout.clone() else {
        return;
    };
    // While one search runs, the next waits for it and then uses the newest text.
    let Some(ticket) = state.search.gate.begin() else {
        return;
    };
    let query = state.search.edit.text.clone();
    let folder = state.search.folder.clone();
    let input = SearchFiles {
        project_id: checkout.project.clone(),
        thread_id: checkout.thread,
        path: folder.clone(),
        query: query.clone(),
        limit: Some(LIMIT),
    };
    app.load(
        FILE_SEARCH,
        input,
        Some(&checkout.project),
        move |app, result: Result<Matches, Failure>| {
            let search = &mut app.features.files.search;
            let Some(again) = search.gate.finish(ticket) else {
                return;
            };
            if search.edit.text != query || search.folder != folder {
                // A late answer to an older question.
                if again && search.active() && search.edit.text.len() <= LONGEST {
                    run(app);
                }
                return;
            }
            match result {
                Ok(matches) => {
                    search.failure = None;
                    search.show(query, matches);
                }
                Err(failure) => {
                    search.found = None;
                    search.hits.clear();
                    search.failure = Some(failure.clone());
                    halt(app, &failure);
                    return;
                }
            }
            if again {
                run(app);
            }
        },
    );
}

impl Search {
    fn show(&mut self, query: String, matches: Matches) {
        let cursor = self.hits.cursor().map(str::to_owned);
        // The same question again leaves closed files closed.
        let same = self.found.as_ref().is_some_and(|f| f.query == query);
        let closed: Vec<String> = self
            .hits
            .children(None)
            .filter(|id| same && !self.hits.is_expanded(id))
            .map(str::to_owned)
            .collect();
        self.hits.clear();
        let length = query.chars().count();
        for found in &matches.matches {
            self.hits.insert_branch(
                None,
                found.path.as_str(),
                Hit {
                    label: match found.path.rsplit_once('/') {
                        Some((folder, name)) => visible(&format!("{name} · {folder}")),
                        None => visible(&found.path),
                    },
                    path: found.path.clone(),
                    spot: None,
                },
            );
            self.hits.insert(
                Some(&found.path),
                format!("{}//{}", found.path, found.line),
                Hit {
                    label: visible(found.preview.trim()),
                    path: found.path.clone(),
                    spot: Some(Spot {
                        line: found.line,
                        column: found.column,
                        length,
                    }),
                },
            );
        }
        self.hits.expand_all();
        for id in &closed {
            if self.hits.contains(id) {
                self.hits.set_expanded(id, false);
            }
        }
        if let Some(cursor) = cursor.filter(|id| self.hits.contains(id)) {
            self.hits.select(&cursor);
        }
        self.found = Some(Found {
            query,
            count: matches.matches.len(),
            truncated: matches.truncated,
        });
    }
}

/// A result was pressed.
pub fn pressed(app: &mut App, id: &str) {
    if let Some(hit) = app.features.files.search.hits.get(id) {
        let (path, spot) = (hit.path.clone(), hit.spot);
        super::doc::open(app, path, None, spot);
    }
}
