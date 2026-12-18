//! GitHub.com only. The owner explicitly selects the repository and the
//! trusted gh binary. Never push, launch a git remote or publish comments.
//! All subprocess calls run outside the profile lock.
mod gh;
mod receipt;
mod repository;
mod response;

use lil_code_protocol::{
    CreatePull, Grant, ListPulls, PublishedPull, PullDetails, PullList, ReadPull,
};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use self::{
    receipt::ReceiptKey,
    repository::{Checkout, valid_branch, valid_oid},
};
use crate::{App, Error, Result, db::Db, threads};

const TIMEOUT: Duration = Duration::from_secs(20);

fn unavailable() -> Error {
    Error::conflict(
        "github_unavailable",
        "Check GitHub CLI login, access and connection",
    )
}

fn stale() -> Error {
    Error::conflict(
        "stale_head",
        "Refresh and review the local and published branch commits",
    )
}

fn wrong_repo() -> Error {
    Error::conflict("repository_mismatch", "Expected one matching GitHub origin")
}

pub(crate) fn uncertain() -> Error {
    Error::conflict(
        "publication_unknown",
        "Publication is pending or unconfirmed. Inspect GitHub before any new attempt",
    )
}

fn query(
    app: &Arc<App>,
    grant: &Grant,
    project: &str,
    thread: Option<&str>,
    repository: &str,
    query: gh::Query<'_>,
) -> Result<Value> {
    static READERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let _reader = READERS.try_acquire().map_err(|_| threads::busy())?;
    let parts = repository::parts(repository)?;
    let resolve = |db: &Db| Checkout::resolve(app, db, grant, project, thread, false);
    let (target, program) = {
        let db = app.lock()?;
        (resolve(&db)?, gh::executable(app, &db)?)
    };
    let deadline = Instant::now() + TIMEOUT;
    target.check_origin(repository, deadline)?;
    let repo = gh::read(&program, parts, query, deadline)?;
    response::check_repository(&repo, repository)?;
    if resolve(&*app.lock()?)? != target {
        return Err(wrong_repo());
    }
    Ok(repo)
}

pub(crate) fn list(
    app: &Arc<App>,
    grant: &Grant,
    request: ListPulls,
    _: Option<blake3::Hash>,
) -> Result<PullList> {
    if request.head.as_ref().is_some_and(|h| !valid_branch(h)) {
        return Err(Error::invalid("Expected a branch name"));
    }
    let repo = query(
        app,
        grant,
        &request.project_id,
        request.thread_id.as_deref(),
        &request.repository,
        gh::Query::List(request.head.as_deref()),
    )?;
    response::list(&repo, &request)
}

pub(crate) fn read(
    app: &Arc<App>,
    grant: &Grant,
    request: ReadPull,
    _: Option<blake3::Hash>,
) -> Result<PullDetails> {
    if !(1..=i32::MAX as u32).contains(&request.number) {
        return Err(Error::invalid("Expected a pull request number"));
    }
    let repo = query(
        app,
        grant,
        &request.project_id,
        request.thread_id.as_deref(),
        &request.repository,
        gh::Query::Details(request.number),
    )?;
    response::details(&repo, &request)
}

fn validate_create(request: &CreatePull) -> Result<()> {
    if !request.publish
        || !valid_branch(&request.head)
        || !valid_branch(&request.base)
        || request.head == request.base
        || !valid_oid(&request.expected_head)
        || request.title.trim().is_empty()
        || request.title.len() > 256
        || request.title.chars().any(char::is_control)
        || request
            .body
            .as_ref()
            .is_some_and(|s| s.len() > 65536 || s.contains('\0'))
    {
        return Err(Error::invalid(
            "Confirm publication with two branch names, reviewed SHA and title",
        ));
    }
    Ok(())
}

pub(crate) fn create(
    app: &Arc<App>,
    grant: &Grant,
    request: CreatePull,
    hash: Option<blake3::Hash>,
) -> Result<PublishedPull> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE_AT_A_TIME.try_lock().map_err(|_| threads::busy())?;
    let receipt = ReceiptKey {
        client: &grant.client_id,
        request: &request.request_id,
        fingerprint: hash.ok_or_else(Error::internal)?,
    };
    let parts = repository::parts(&request.repository)?;
    validate_create(&request)?;
    let resolve = |db: &Db| {
        Checkout::resolve(
            app,
            db,
            grant,
            &request.project_id,
            request.thread_id.as_deref(),
            true,
        )
    };
    let (target, program) = {
        let db = app.lock()?;
        (resolve(&db)?, gh::executable(app, &db)?)
    };
    let deadline = Instant::now() + TIMEOUT;
    target.check_head(&request, deadline)?;
    let repository_id = gh::preflight(&program, parts, &request, deadline)?;

    // Recheck the local branch and authority after remote I/O and before dispatch.
    target.check_head(&request, deadline)?;
    {
        let db = app.lock()?;
        if resolve(&db)? != target || gh::executable(app, &db)? != program {
            return Err(wrong_repo());
        }
        if Instant::now() >= deadline {
            return Err(unavailable());
        }
        if let Some(saved) = receipt.reserve(&db)? {
            return Ok(saved);
        }
    }
    let result =
        gh::publish(&program, &request, &repository_id, deadline).map_err(|_| uncertain())?;
    receipt.complete(app, &result)?;
    Ok(result)
}
