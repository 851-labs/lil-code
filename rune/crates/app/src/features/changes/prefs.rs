//! What the person typed once and shouldn't have to type again: a GitHub
//! repository per project and the name on their commits. Nothing secret.

use crate::App;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    pub repositories: BTreeMap<String, String>,
    pub author_name: String,
    pub author_email: String,
}

#[derive(Default)]
pub(super) struct Prefs {
    asked: bool,
    pub saved: Saved,
}

fn path(data: &Path) -> PathBuf {
    data.join("changes.json")
}

/// Read once per connection. A missing or damaged file means nothing saved.
pub(super) fn load(app: &mut App) {
    let state = &mut app.features.changes;
    if std::mem::replace(&mut state.prefs.asked, true) {
        return;
    }
    let (file, generation) = (path(&app.data), state.generation);
    let work = async move {
        let read = move || {
            let bytes = fs::read(file).ok()?;
            serde_json::from_slice::<Saved>(&bytes).ok()
        };
        tokio::task::spawn_blocking(read).await.ok().flatten()
    };
    app.link.run(work, move |app, saved| {
        let state = &mut app.features.changes;
        if let Some(saved) = saved.filter(|_| state.generation == generation) {
            state.prefs.saved = saved;
            state.tree.prefill(&state.prefs.saved);
            super::pulls::prefill(app);
        }
    });
}

/// Best effort. Losing these only means typing them again.
pub(super) fn save(app: &App) {
    let saved = app.features.changes.prefs.saved.clone();
    let (folder, file) = (app.data.clone(), path(&app.data));
    let work = async move {
        let write = move || write(&folder, &file, &saved);
        tokio::task::spawn_blocking(write).await.ok();
    };
    app.link.run(work, |_, ()| ());
}

fn write(folder: &Path, file: &Path, saved: &Saved) -> Option<()> {
    let mut maker = fs::DirBuilder::new();
    maker.recursive(true).mode(0o700).create(folder).ok()?;
    let draft = file.with_extension(format!("{}.new", lil_rune_core::fresh_id()));
    let bytes = serde_json::to_vec(saved).ok()?;
    let mut options = fs::OpenOptions::new();
    let written = options
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&draft)
        .and_then(|mut out| out.write_all(&bytes))
        .and_then(|()| fs::rename(&draft, file));
    if written.is_err() {
        fs::remove_file(&draft).ok();
    }
    written.ok()
}
