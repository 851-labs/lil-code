//! A project's own access can end while the app stays connected: the server
//! deletes its tokens when the project's folder or trust changes. Nothing is
//! asked again until the person has looked and says to continue.

use super::Place;
use crate::{App, ui};
use lil_rune_core::{Failure, protocol::methods::Method};
use rune::{El, col, row};
use rune_kit::{ButtonVariant, Callout, Kit};
use serde::{Serialize, de::DeserializeOwned};

/// [`App::read`], noticing when the project's access has ended.
pub(super) fn read<I, O>(
    app: &mut App,
    method: Method<I, O>,
    query: I,
    project: &str,
    done: impl FnOnce(&mut App, Result<O, Failure>) + Send + 'static,
) where
    I: Serialize + Send + Sync + 'static,
    O: DeserializeOwned + Send + 'static,
{
    let id = project.to_owned();
    app.read(method, query, Some(project), move |app, result| {
        if let Err(failure) = &result {
            notice(app, &id, failure);
        }
        done(app, result);
    });
}

/// Stop using a project whose access ended, and drop what it showed. Words
/// the person typed stay.
pub(super) fn notice(app: &mut App, project: &str, failure: &Failure) {
    if !failure.revoked() {
        return;
    }
    let here = super::place(app).is_some_and(|place| place.project == project);
    let state = &mut app.features.changes;
    state.halted.insert(project.to_owned());
    if here {
        state.unload();
    }
}

pub(super) fn ended(app: &App, project: &str) -> bool {
    app.features.changes.halted.contains(project)
}

/// The open checkout, unless its access ended.
pub(super) fn open(app: &App) -> Option<Place> {
    super::place(app).filter(|place| !ended(app, &place.project))
}

fn resume(app: &mut App, project: &str) {
    if !app.features.changes.halted.remove(project) {
        return;
    }
    app.renew_project(project);
    app.features.changes.unload();
    super::opened(app);
}

pub(super) fn view(app: &App, k: &Kit) -> Option<El> {
    let project = super::place(app)?.project;
    if !ended(app, &project) {
        return None;
    }
    let mut words = "The server stopped accepting this app’s access to the project. Its folder or trust may have changed. Check it, then continue. Anything you typed here is kept.".to_owned();
    // A renewed token can't repeat what the old one sent.
    if app
        .unresolved
        .iter()
        .any(|entry| entry.item.authority == lil_rune_core::Authority::Project(project.clone()))
    {
        words.push_str(" Unconfirmed actions in this project can’t be retried after that.");
    }
    let resume = ui::button(
        k,
        "changes-resume",
        "Continue",
        ButtonVariant::Neutral,
        true,
        move |app, _| resume(app, &project),
    );
    Some(
        col().w_full().px(12.0).pb(10.0).child(
            Callout::danger()
                .wrap_anywhere()
                .title("Git access ended")
                .description(words)
                .child(row().pt(6.0).child(resume))
                .build(k)
                .role("alert"),
        ),
    )
}
