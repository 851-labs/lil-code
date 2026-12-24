//! Every change this panel asks for goes through here, so a second, fresh
//! request can't follow one that is still on its way or was never confirmed.
//! That holds after leaving the page, reconnecting or restarting, because the
//! app keeps unconfirmed requests exactly as they were sent.

use super::{Place, access, words};
use crate::App;
use lil_rune_core::{
    Failure,
    protocol::methods::{self, Method},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

/// What was asked for.
#[derive(Clone)]
pub(super) struct Write {
    pub request: String,
    method: String,
    input: Value,
}

impl Write {
    pub fn text(&self, name: &str) -> Option<&str> {
        self.input.get(name)?.as_str()
    }

    pub fn list(&self, name: &str) -> Vec<String> {
        let items = self.input.get(name).and_then(Value::as_array);
        let texts = items.into_iter().flatten().filter_map(Value::as_str);
        texts.map(str::to_owned).collect()
    }

    pub fn is<I, O>(&self, method: Method<I, O>) -> bool {
        self.method == method.name()
    }

    fn project(&self) -> Option<&str> {
        self.text("projectId")
    }

    fn git(&self) -> bool {
        self.method.starts_with("git.")
    }
}

/// A write that a new one has to wait for.
pub(super) struct Waiting {
    pub write: Write,
    /// Still on its way. Otherwise its outcome isn't known.
    pub sending: bool,
    pub failure: Option<Failure>,
}

/// [`App::send`], remembered until it's answered.
pub(super) fn send<I, O>(
    app: &mut App,
    method: Method<I, O>,
    input: I,
    project: &str,
    label: String,
    done: impl FnOnce(&mut App, Result<O, Failure>) + Send + 'static,
) where
    I: Serialize + Send + Sync + 'static,
    O: DeserializeOwned + Send + 'static,
{
    let write = Write {
        method: method.name().to_owned(),
        input: serde_json::to_value(&input).unwrap_or_default(),
        request: String::new(),
    };
    let request = write.text("requestId").unwrap_or_default().to_owned();
    app.features.changes.sending.push(Write {
        request: request.clone(),
        ..write
    });
    let id = project.to_owned();
    app.send(method, input, Some(project), label, move |app, result| {
        let sending = &mut app.features.changes.sending;
        sending.retain(|write| write.request != request);
        if let Err(failure) = &result {
            access::notice(app, &id, failure);
        }
        done(app, result);
    });
}

fn first(app: &App, fits: impl Fn(&Write) -> bool) -> Option<Waiting> {
    let lost = app.unresolved.iter().find_map(|entry| {
        let item = &entry.item;
        if !super::METHODS.contains(&item.method.as_str()) {
            return None;
        }
        let write = Write {
            request: item.request_id.clone(),
            method: item.method.clone(),
            input: serde_json::from_str(item.body()).unwrap_or_default(),
        };
        fits(&write).then(|| Waiting {
            write,
            sending: false,
            failure: entry.failure.clone(),
        })
    });
    lost.or_else(|| {
        let write = app.features.changes.sending.iter().find(|w| fits(w))?;
        Some(Waiting {
            write: write.clone(),
            sending: true,
            failure: None,
        })
    })
}

/// The folder a request works in, if the lists on screen say.
fn folder<'a>(app: &'a App, project: &str, thread: Option<&str>) -> Option<&'a str> {
    if let Some(id) = thread {
        let thread = app.shared.threads.iter().find(|t| t.thread_id == id)?;
        if thread.location.kind != "local" {
            return thread.path.as_deref();
        }
    }
    app.project(project)?.path.as_deref()
}

/// Whether a write works in this checkout. Conversations can share one. When
/// that can't be told, assume they do.
fn shares(app: &App, place: &Place, write: &Write) -> bool {
    if write.project() != Some(&place.project) {
        return false;
    }
    let thread = write.text("threadId");
    if thread == place.thread.as_deref() {
        return true;
    }
    let theirs = folder(app, &place.project, thread);
    let ours = folder(app, &place.project, place.thread.as_deref());
    theirs.is_none() || ours.is_none() || theirs == ours
}

/// A Git change to this checkout.
pub(super) fn git(app: &App, place: &Place) -> Option<Waiting> {
    first(app, |write| write.git() && shares(app, place, write))
}

/// A restore of this file, from any turn.
pub(super) fn restore(app: &App, path: &str) -> Option<Waiting> {
    let place = super::place(app)?;
    first(app, |write| {
        write.is(methods::CHANGES_RESTORE)
            && write.text("path") == Some(path)
            && shares(app, &place, write)
    })
}

/// A worktree removal in this project.
pub(super) fn removal(app: &App, project: &str) -> Option<Waiting> {
    first(app, |write| {
        write.is(methods::WORKTREE_REMOVE) && write.project() == Some(project)
    })
}

/// A pull request being published from anywhere.
pub(super) fn publication(app: &App) -> Option<Waiting> {
    first(app, |write| write.is(methods::PULL_CREATE))
}

/// Whether it was sent from this checkout.
pub(super) fn from_here(app: &App, write: &Write) -> bool {
    super::place(app).is_some_and(|place| {
        write.project() == Some(&place.project) && write.text("threadId") == place.thread.as_deref()
    })
}

/// Whether a request is still in the app's list of unconfirmed ones.
pub(super) fn unconfirmed(app: &App, request: &str) -> bool {
    let mut entries = app.unresolved.iter();
    entries.any(|entry| entry.item.request_id == request)
}

/// Something else got there while the question was open.
pub(super) fn refused(app: &mut App) {
    app.notify("Nothing was done. An earlier action isn’t confirmed yet.");
}

/// The server refused a write whose page is gone, so say it here.
pub(super) fn missed(app: &mut App, what: &str, failure: &Failure) {
    match words::explain(failure) {
        Some((title, _)) if !failure.uncertain() => app.notify(format!("{what}: {title}.")),
        _ => app.missed(what, failure),
    }
}

#[cfg(test)]
pub(super) fn sending(app: &App) -> &[Write] {
    &app.features.changes.sending
}
