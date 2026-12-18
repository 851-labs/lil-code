//! GitHub.com only. The owner explicitly selects the repository and the
//! trusted gh binary. Never push, launch a git remote or publish comments.
//! All subprocess calls run outside the profile lock.
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use lil_code_protocol::{
    CreatePull, Grant, ListPulls, PublishedPull, Pull, PullCheck, PullDetails, PullList, ReadPull,
    ReviewComment, ReviewThread,
};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::{
    App,
    api::Call,
    checkout,
    db::Db,
    error::{Error, Result},
    git, threads,
};

const LIMIT: usize = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);

const LIST: &str = r#"query LilCodeList($owner: String!, $repo: String!, $head: String) {
  repository(owner: $owner, name: $repo) {
    nameWithOwner
    pullRequests(first: 20, states: [OPEN], headRefName: $head, orderBy: {field: UPDATED_AT, direction: DESC}) {
      totalCount
      nodes {
        number title state isDraft baseRefName headRefName headRefOid
        headRepository { nameWithOwner }
      }
    }
  }
}"#;

const READ: &str = r#"query LilCodeRead($owner: String!, $repo: String!, $number: Int!) {
  repository(owner: $owner, name: $repo) {
    nameWithOwner
    pullRequest(number: $number) {
      number title state isDraft body baseRefName headRefName headRefOid reviewDecision
      headRepository { nameWithOwner }
      commits(last: 1) { nodes { commit { oid statusCheckRollup {
        state
        contexts(first: 50) { totalCount nodes {
          __typename
          ... on CheckRun { name status conclusion }
          ... on StatusContext { context state }
        } }
      } } } }
      reviewThreads(first: 20) { totalCount nodes {
        path line isResolved isOutdated
        comments(first: 5) { totalCount nodes { author { login } body } }
      } }
    }
  }
}"#;

const VERIFY: &str = r#"query LilCodeVerify($owner: String!, $repo: String!, $head: String!, $base: String!) {
  repository(owner: $owner, name: $repo) {
    id nameWithOwner viewerPermission
    head: ref(qualifiedName: $head) { target { oid } }
    base: ref(qualifiedName: $base) { target { oid } }
  }
}"#;

const PUBLISH: &str = r#"mutation LilCodeCreate($input: CreatePullRequestInput!) {
  createPullRequest(input: $input) {
    clientMutationId
    pullRequest {
      number title state isDraft baseRefName headRefName headRefOid
      repository { id nameWithOwner }
      headRepository { id nameWithOwner }
    }
  }
}"#;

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

fn repository_parts(repository: &str) -> Result<(&str, &str)> {
    let valid = |s: &str, extra: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(b as char))
    };
    repository
        .split_once('/')
        .filter(|(owner, repo)| {
            (1..=39).contains(&owner.len())
                && valid(owner, "-")
                && !owner.starts_with('-')
                && !owner.ends_with('-')
                && (1..=100).contains(&repo.len())
                && !matches!(*repo, "." | "..")
                && valid(repo, "-_.")
        })
        .ok_or(Error::invalid("Expected a GitHub owner/repository"))
}

fn matches_origin(repository: &str, remote: &[u8]) -> bool {
    let Some(url) = std::str::from_utf8(remote)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
    else {
        return false;
    };
    [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .any(|prefix| {
        url.strip_prefix(prefix).is_some_and(|path| {
            path.strip_suffix(".git")
                .unwrap_or(path)
                .eq_ignore_ascii_case(repository)
        })
    })
}

fn branch(s: &str) -> bool {
    (1..=250).contains(&s.len())
        && s != "HEAD"
        && !s.starts_with('-')
        && !s.ends_with('.')
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
        && s.split('/')
            .all(|t| !t.is_empty() && !t.starts_with('.') && !t.ends_with(".lock"))
}

fn oid(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(PartialEq)]
struct Checkout {
    root: PathBuf,
    folder: PathBuf,
    identity: (u64, u64),
}

fn checkout(
    app: &Arc<App>,
    db: &Db,
    grant: &Grant,
    project: &str,
    thread: Option<&str>,
    write: bool,
) -> Result<Checkout> {
    if grant.client_id != "owner" || !grant.allows("admin") {
        return Err(Error::forbidden());
    }
    if app.shutdown.is_cancelled() {
        return Err(Error::conflict("stopping", "Server is stopping"));
    }
    let call = Call {
        app,
        db,
        grant,
        changed: None,
        effect: None,
        welcome: None,
        session: None,
    };
    let root = checkout::resolve(&call, project, None, false)?;
    let folder = checkout::resolve(&call, project, thread, write)?;
    let identity = threads::identity(&folder)?;
    Ok(Checkout {
        root,
        folder,
        identity,
    })
}

impl Checkout {
    fn check(
        &self,
        repository: &str,
        create: Option<&CreatePull>,
        deadline: Instant,
    ) -> Result<()> {
        let dir = &self.folder;
        if !git::repository(dir, deadline)? {
            return Err(wrong_repo());
        }
        let run = |cwd: &Path, args: &[&str]| git::checked(git::git(cwd).args(args), deadline);
        if dir != &self.root {
            let args = &["rev-parse", "--path-format=absolute", "--git-common-dir"];
            if !git::repository(&self.root, deadline)? || run(dir, args)? != run(&self.root, args)?
            {
                return Err(wrong_repo());
            }
        }
        // Validate the configured value and Git's resolved fetch and push
        // addresses. A second URL or a rewrite to a different host fails closed.
        for args in [
            &["config", "--no-includes", "--get-all", "remote.origin.url"][..],
            &["remote", "get-url", "--all", "origin"],
            &["remote", "get-url", "--all", "--push", "origin"],
        ] {
            if !matches_origin(repository, &run(dir, args).map_err(|_| wrong_repo())?) {
                return Err(wrong_repo());
            }
        }
        if let Some(p) = create {
            let branch = run(dir, &["symbolic-ref", "-q", "HEAD"]).map_err(|_| stale())?;
            let head =
                run(dir, &["rev-parse", "--verify", "HEAD^{commit}"]).map_err(|_| stale())?;
            if branch != format!("refs/heads/{}\n", p.head).as_bytes()
                || head.strip_suffix(b"\n") != Some(p.expected_head.as_bytes())
            {
                return Err(stale());
            }
        }
        Ok(())
    }
}

fn executable(app: &App, db: &Db) -> Result<PathBuf> {
    let disabled = || Error::conflict("github_disabled", "Configure --gh and --provider-network");
    let path = app
        .providers
        .gh
        .as_deref()
        .filter(|p| p.is_absolute() && app.providers.network)
        .ok_or_else(disabled)?
        .canonicalize()
        .map_err(|_| disabled())?;
    let meta = path.metadata().map_err(|_| disabled())?;
    if !meta.is_file()
        || meta.mode() & 0o111 == 0
        || meta.mode() & 0o022 != 0
        // SAFETY: geteuid has no preconditions.
        || (meta.uid() != 0 && meta.uid() != unsafe { libc::geteuid() })
        || meta.nlink() != 1
        || crate::sandbox::contains(&db.profile, &path).unwrap_or(true)
    {
        return Err(disabled());
    }
    // An executable writable via another project's grant would let that
    // project run code as the owner's authenticated GitHub CLI.
    for project in db.list::<lil_code_protocol::Project>("project")? {
        if let Some(b) = db.local::<lil_code_protocol::Binding>("binding", &project.project_id)? {
            let folder = Path::new(&b.path);
            if path.starts_with(folder)
                || (b.trusted
                    && folder.exists()
                    && crate::sandbox::contains(folder, &path).unwrap_or(true))
            {
                return Err(disabled());
            }
        }
    }
    Ok(path)
}

// gh owns its local account. No bearer token, authentication override,
// proxy, CLI debug flag, user payload or repository path goes into argv.
fn graphql(program: &Path, query: &str, variables: Value, deadline: Instant) -> Result<Value> {
    let mut cmd = Command::new(program);
    cmd.current_dir("/")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
        .env("GH_NO_TELEMETRY", "1")
        .env("NO_COLOR", "1")
        .args([
            "api",
            "graphql",
            "--hostname",
            "github.com",
            "--method",
            "POST",
            "--input",
            "-",
        ]);
    if let Some(home) = std::env::var_os("HOME").filter(|s| Path::new(s).is_absolute()) {
        cmd.env("HOME", home);
    }
    let input = Zeroizing::new(serde_json::to_vec(
        &json!({"query":query,"variables":variables}),
    )?);
    let out =
        git::run_with_input(&mut cmd, LIMIT, deadline, Some(&input)).map_err(|_| unavailable())?;
    if out.truncated || !out.status.success() {
        return Err(unavailable());
    }
    let mut value: Value = serde_json::from_slice(&out.bytes).map_err(|_| unavailable())?;
    if value
        .get("errors")
        .is_some_and(|e| !e.as_array().is_some_and(Vec::is_empty))
        || !value["data"].is_object()
    {
        return Err(unavailable());
    }
    Ok(value["data"].take())
}

fn string(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(unavailable)
}
fn optional(v: &Value) -> Result<Option<String>> {
    if v.is_null() {
        Ok(None)
    } else {
        Ok(Some(string(v)?.to_owned()))
    }
}
fn number(v: &Value) -> Result<u32> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(unavailable)
}
fn flag(v: &Value) -> Result<bool> {
    v.as_bool().ok_or_else(unavailable)
}

fn pull(repo: &str, p: &Value) -> Result<Pull> {
    let n = number(&p["number"])?;
    let sha = string(&p["headRefOid"])?;
    if n == 0 || !oid(sha) {
        return Err(unavailable());
    }
    Ok(Pull {
        repository: repo.to_owned(),
        number: n,
        url: format!("https://github.com/{repo}/pull/{n}"),
        title: string(&p["title"])?.to_owned(),
        state: string(&p["state"])?.to_owned(),
        draft: flag(&p["isDraft"])?,
        base: string(&p["baseRefName"])?.to_owned(),
        head: string(&p["headRefName"])?.to_owned(),
        head_oid: sha.to_owned(),
        head_repository: optional(&p["headRepository"]["nameWithOwner"])?,
    })
}

fn page<T>(
    v: &Value,
    limit: usize,
    cut: &mut bool,
    mut parse: impl FnMut(&Value, &mut bool) -> Result<T>,
) -> Result<(Vec<T>, u32)> {
    let count = number(&v["totalCount"])?;
    let nodes = v["nodes"]
        .as_array()
        .filter(|a| a.len() <= limit && a.len() <= count as usize)
        .ok_or_else(unavailable)?;
    *cut |= nodes.len() < count as usize;
    let items = nodes
        .iter()
        .map(|node| parse(node, cut))
        .collect::<Result<Vec<_>>>()?;
    Ok((items, count))
}

fn check(v: &Value, _: &mut bool) -> Result<PullCheck> {
    match string(&v["__typename"])? {
        "CheckRun" => Ok(PullCheck {
            name: string(&v["name"])?.to_owned(),
            status: string(&v["status"])?.to_owned(),
            conclusion: optional(&v["conclusion"])?,
        }),
        "StatusContext" => Ok(PullCheck {
            name: string(&v["context"])?.to_owned(),
            status: string(&v["state"])?.to_owned(),
            conclusion: None,
        }),
        _ => Err(unavailable()),
    }
}

fn review(v: &Value, cut: &mut bool) -> Result<ReviewThread> {
    let (comments, comment_count) = page(&v["comments"], 5, cut, |node, _| {
        Ok(ReviewComment {
            author: optional(&node["author"]["login"])?,
            body: string(&node["body"])?.to_owned(),
        })
    })?;
    Ok(ReviewThread {
        path: string(&v["path"])?.to_owned(),
        line: if v["line"].is_null() {
            None
        } else {
            Some(number(&v["line"])?)
        },
        resolved: flag(&v["isResolved"])?,
        outdated: flag(&v["isOutdated"])?,
        comments,
        comment_count,
    })
}

fn query(
    app: &Arc<App>,
    grant: &Grant,
    project: &str,
    thread: Option<&str>,
    repository: &str,
    query: &str,
    mut variables: Value,
) -> Result<Value> {
    static READERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let _reader = READERS.try_acquire().map_err(|_| threads::busy())?;
    let (owner, repo) = repository_parts(repository)?;
    let resolve = |db: &Db| checkout(app, db, grant, project, thread, false);
    let target = resolve(&*app.lock()?)?;
    let gh = executable(app, &*app.lock()?)?;
    let deadline = Instant::now() + TIMEOUT;
    target.check(repository, None, deadline)?;
    variables["owner"] = json!(owner);
    variables["repo"] = json!(repo);
    let repo = graphql(&gh, query, variables, deadline)?["repository"].take();
    if !string(&repo["nameWithOwner"])?.eq_ignore_ascii_case(repository)
        || resolve(&*app.lock()?)? != target
    {
        return Err(wrong_repo());
    }
    Ok(repo)
}

pub(crate) fn list(
    app: &Arc<App>,
    grant: &Grant,
    p: ListPulls,
    _: Option<blake3::Hash>,
) -> Result<PullList> {
    if p.head.as_ref().is_some_and(|h| !branch(h)) {
        return Err(Error::invalid("Expected a branch name"));
    }
    let repo = query(
        app,
        grant,
        &p.project_id,
        p.thread_id.as_deref(),
        &p.repository,
        LIST,
        json!({"head":p.head}),
    )?;
    let mut truncated = false;
    let (pulls, total_count) = page(&repo["pullRequests"], 20, &mut truncated, |v, _| {
        let entry = pull(&p.repository, v)?;
        if entry.state != "OPEN" || p.head.as_ref().is_some_and(|h| *h != entry.head) {
            return Err(unavailable());
        }
        Ok(entry)
    })?;
    Ok(PullList {
        pulls,
        total_count,
        truncated,
    })
}

pub(crate) fn read(
    app: &Arc<App>,
    grant: &Grant,
    p: ReadPull,
    _: Option<blake3::Hash>,
) -> Result<PullDetails> {
    if !(1..=i32::MAX as u32).contains(&p.number) {
        return Err(Error::invalid("Expected a pull request number"));
    }
    let repo = query(
        app,
        grant,
        &p.project_id,
        p.thread_id.as_deref(),
        &p.repository,
        READ,
        json!({"number":p.number}),
    )?;
    let raw = &repo["pullRequest"];
    if raw.is_null() {
        return Err(Error::missing());
    }
    let pull = pull(&p.repository, raw)?;
    let commit = &raw["commits"]["nodes"][0]["commit"];
    if pull.number != p.number || string(&commit["oid"])? != pull.head_oid {
        return Err(stale());
    }
    let mut truncated = false;
    let (reviews, review_count) = page(&raw["reviewThreads"], 20, &mut truncated, review)?;
    let rollup = commit.get("statusCheckRollup").ok_or_else(unavailable)?;
    let (checks, check_count, check_state) = if rollup.is_null() {
        (vec![], 0, None)
    } else {
        let (checks, count) = page(&rollup["contexts"], 50, &mut truncated, check)?;
        (checks, count, Some(string(&rollup["state"])?.to_owned()))
    };
    Ok(PullDetails {
        pull,
        body: string(&raw["body"])?.to_owned(),
        review_decision: optional(&raw["reviewDecision"])?,
        check_state,
        checks,
        check_count,
        reviews,
        review_count,
        truncated,
    })
}

fn preflight(program: &Path, p: &CreatePull, deadline: Instant) -> Result<String> {
    let (owner, repo) = repository_parts(&p.repository)?;
    let data = graphql(
        program,
        VERIFY,
        json!({
            "owner":owner,"repo":repo, "head":format!("refs/heads/{}",p.head),
            "base":format!("refs/heads/{}",p.base),
        }),
        deadline,
    )?;
    let repo = &data["repository"];
    if !string(&repo["nameWithOwner"])?.eq_ignore_ascii_case(&p.repository) {
        return Err(wrong_repo());
    }
    if !matches!(
        repo["viewerPermission"].as_str(),
        Some("WRITE" | "MAINTAIN" | "ADMIN")
    ) {
        return Err(Error::forbidden());
    }
    if repo["head"]["target"]["oid"] != p.expected_head
        || !repo["base"]["target"]["oid"].as_str().is_some_and(oid)
    {
        return Err(stale());
    }
    let id = string(&repo["id"])?;
    if id.is_empty() || id.len() > 256 {
        return Err(unavailable());
    }
    Ok(id.to_owned())
}

// GitHub's createPullRequest names refs and does not accept an expected
// commit. Return the actual head even if it raced the preflight check.
fn publish(program: &Path, p: &CreatePull, id: &str, deadline: Instant) -> Result<PublishedPull> {
    let tag = crate::uid();
    let data = graphql(
        program,
        PUBLISH,
        json!({"input":{
            "repositoryId":id,"headRepositoryId":id,
            "headRefName":p.head,"baseRefName":p.base,
            "title":p.title,"body":p.body.as_deref().unwrap_or_default(),"draft":p.draft,
            "maintainerCanModify":false,"clientMutationId":tag,
        }}),
        deadline,
    )?;
    let created = &data["createPullRequest"];
    let raw = &created["pullRequest"];
    if created["clientMutationId"] != tag
        || raw["repository"]["id"] != id
        || raw["headRepository"]["id"] != id
        || !string(&raw["repository"]["nameWithOwner"])?.eq_ignore_ascii_case(&p.repository)
        || raw["baseRefName"] != p.base
        || raw["headRefName"] != p.head
    {
        return Err(uncertain());
    }
    let pull = pull(&p.repository, raw)?;
    Ok(PublishedPull {
        head_matches: pull.head_oid == p.expected_head,
        pull,
    })
}

// A committed null receipt is a one-way dispatch fence. On crash, timeout,
// malformed response or any other ambiguity, a retry cannot create another PR.
// Race-check existing receipts and join reservations after releasing the lock.
fn reserve(
    db: &Db,
    client: &str,
    request: &str,
    hash: blake3::Hash,
) -> Result<Option<PublishedPull>> {
    let conflict = || Error::conflict("request_conflict", "Request ID already reserved");
    if db.local::<[u8; 32]>("joining", request)?.is_some()
        || db.local::<[u8; 32]>("forwarded", request)?.is_some()
    {
        return Err(conflict());
    }
    let old = db
        .conn
        .query_row(
            "SELECT fingerprint,result FROM receipts WHERE client=? AND request=?",
            params![client, request],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    if let Some((h, v)) = old {
        if h != hash.as_bytes() {
            return Err(conflict());
        }
        if v == "null" {
            return Err(uncertain());
        }
        return Ok(Some(serde_json::from_str(&v)?));
    }
    db.conn.execute(
        "INSERT INTO receipts VALUES(?,?,?,'null')",
        params![client, request, hash.as_bytes()],
    )?;
    Ok(None)
}

pub(crate) fn create(
    app: &Arc<App>,
    grant: &Grant,
    p: CreatePull,
    hash: Option<blake3::Hash>,
) -> Result<PublishedPull> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE_AT_A_TIME.try_lock().map_err(|_| threads::busy())?;
    let hash = hash.ok_or_else(Error::internal)?;
    repository_parts(&p.repository)?;
    if !p.publish
        || !branch(&p.head)
        || !branch(&p.base)
        || p.head == p.base
        || !oid(&p.expected_head)
        || p.title.trim().is_empty()
        || p.title.len() > 256
        || p.title.chars().any(char::is_control)
        || p.body
            .as_ref()
            .is_some_and(|s| s.len() > 65536 || s.contains('\0'))
    {
        return Err(Error::invalid(
            "Confirm publication with two branch names, reviewed SHA and title",
        ));
    }
    let resolve = |db: &Db| checkout(app, db, grant, &p.project_id, p.thread_id.as_deref(), true);
    let target = resolve(&*app.lock()?)?;
    let gh = executable(app, &*app.lock()?)?;
    let deadline = Instant::now() + TIMEOUT;
    target.check(&p.repository, Some(&p), deadline)?;
    let id = preflight(&gh, &p, deadline)?;
    // Recheck both the local branch and project trust after remote I/O.
    target.check(&p.repository, Some(&p), deadline)?;
    {
        let db = app.lock()?;
        if resolve(&db)? != target || executable(app, &db)? != gh {
            return Err(wrong_repo());
        }
        if Instant::now() >= deadline {
            return Err(unavailable());
        }
        if let Some(saved) = reserve(&db, &grant.client_id, &p.request_id, hash)? {
            return Ok(saved);
        }
    }
    let result = publish(&gh, &p, &id, deadline).map_err(|_| uncertain())?;
    let result_json = serde_json::to_string(&result).map_err(|_| uncertain())?;
    let changed = app
        .lock()
        .map_err(|_| uncertain())?
        .conn
        .execute(
            "UPDATE receipts SET result=? WHERE client=? AND request=? AND fingerprint=?
            AND result='null'",
            params![result_json, grant.client_id, p.request_id, hash.as_bytes()],
        )
        .map_err(|_| uncertain())?;
    if changed != 1 {
        return Err(uncertain());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_only_one_unambiguous_github_origin() {
        for url in [
            "git@github.com:Example/Sample.git",
            "ssh://git@github.com/example/sample.git",
            "https://github.com/example/sample",
        ] {
            assert!(matches_origin(
                "example/sample",
                format!("{url}\n").as_bytes()
            ));
        }
        for url in [
            "https://github.com:443/example/sample",
            "ssh://git@example.invalid/example/sample",
            "https://github.com@example.invalid/example/sample",
            "https://user@github.com/example/sample",
            "https://github.com/example/sample.git?query",
            "git@github.com:example/sample.git\nhttps://github.com/example/sample.git",
            "ext::github.com/example/sample",
        ] {
            assert!(!matches_origin(
                "example/sample",
                format!("{url}\n").as_bytes()
            ));
        }
    }

    #[test]
    fn bounded_subprocess_rejects_a_hung_peer() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("slow-cli");
        std::fs::write(&script, "#!/bin/sh\nexec /bin/sleep 15\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let start = Instant::now();
        let result = graphql(&script, READ, json!({}), start + Duration::from_millis(150));
        assert_eq!(result.unwrap_err().1, "github_unavailable");
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
