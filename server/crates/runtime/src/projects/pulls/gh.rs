//! GitHub CLI trust boundary, fixed GraphQL operations and bounded child I/O.
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use lil_code_protocol::{Binding, CreatePull, Project, PublishedPull};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{response, unavailable};
use crate::{App, Error, Result, db::Db, projects::git, sandbox};

const LIMIT: usize = 2 * 1024 * 1024;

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

pub(super) fn executable(app: &App, db: &Db) -> Result<PathBuf> {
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
        || (meta.uid() != 0 && meta.uid() != rustix::process::geteuid().as_raw())
        || meta.nlink() != 1
        || sandbox::contains(&db.profile, &path).unwrap_or(true)
    {
        return Err(disabled());
    }
    // An executable writable via another project's grant would let that
    // project run code as the owner's authenticated GitHub CLI.
    for project in db.list::<Project>("project")? {
        if let Some(b) = db.local::<Binding>("binding", &project.project_id)? {
            let folder = Path::new(&b.path);
            if path.starts_with(folder)
                || (b.trusted
                    && folder.exists()
                    && sandbox::contains(folder, &path).unwrap_or(true))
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

pub(super) enum Query<'a> {
    List(Option<&'a str>),
    Details(u32),
}

pub(super) fn read(
    program: &Path,
    (owner, repo): (&str, &str),
    query: Query<'_>,
    deadline: Instant,
) -> Result<Value> {
    let (document, variables) = match query {
        Query::List(head) => (LIST, json!({"owner":owner,"repo":repo,"head":head})),
        Query::Details(number) => (READ, json!({"owner":owner,"repo":repo,"number":number})),
    };
    Ok(graphql(program, document, variables, deadline)?["repository"].take())
}

pub(super) fn preflight(
    program: &Path,
    (owner, repo): (&str, &str),
    request: &CreatePull,
    deadline: Instant,
) -> Result<String> {
    let variables = json!({
        "owner": owner,
        "repo": repo,
        "head": format!("refs/heads/{}", request.head),
        "base": format!("refs/heads/{}", request.base),
    });
    let data = graphql(program, VERIFY, variables, deadline)?;
    response::verified_id(&data["repository"], request)
}

pub(super) fn publish(
    program: &Path,
    request: &CreatePull,
    repository_id: &str,
    deadline: Instant,
) -> Result<PublishedPull> {
    let tag = crate::uid();
    let input = json!({
        "repositoryId": repository_id,
        "headRepositoryId": repository_id,
        "headRefName": request.head,
        "baseRefName": request.base,
        "title": request.title,
        "body": request.body.as_deref().unwrap_or_default(),
        "draft": request.draft,
        "maintainerCanModify": false,
        "clientMutationId": tag,
    });
    let data = graphql(program, PUBLISH, json!({"input":input}), deadline)?;
    response::published(&data["createPullRequest"], request, repository_id, &tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn bounded_subprocess_rejects_a_hung_peer() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("slow-cli");
        std::fs::write(&script, "#!/bin/sh\nexec /bin/sleep 15\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let start = Instant::now();
        let result = graphql(&script, READ, json!({}), start + Duration::from_millis(150));
        assert_eq!(result.unwrap_err().code, "github_unavailable");
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
