//! Validate untrusted GitHub responses and expose only the public pull fields.
use lil_code_protocol::{
    CreatePull, ListPulls, PublishedPull, Pull, PullCheck, PullDetails, PullList, ReadPull,
    ReviewComment, ReviewThread,
};
use serde_json::Value;

use super::{repository::valid_oid, stale, unavailable, uncertain, wrong_repo};
use crate::{Error, Result};

fn string(value: &Value) -> Result<&str> {
    value.as_str().ok_or_else(unavailable)
}

fn optional(value: &Value) -> Result<Option<String>> {
    if value.is_null() {
        Ok(None)
    } else {
        Ok(Some(string(value)?.to_owned()))
    }
}

fn number(value: &Value) -> Result<u32> {
    value
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .ok_or_else(unavailable)
}

fn flag(value: &Value) -> Result<bool> {
    value.as_bool().ok_or_else(unavailable)
}

fn pull(repo: &str, raw: &Value) -> Result<Pull> {
    let number = number(&raw["number"])?;
    let sha = string(&raw["headRefOid"])?;
    if number == 0 || !valid_oid(sha) {
        return Err(unavailable());
    }
    Ok(Pull {
        repository: repo.to_owned(),
        number,
        url: format!("https://github.com/{repo}/pull/{number}"),
        title: string(&raw["title"])?.to_owned(),
        state: string(&raw["state"])?.to_owned(),
        draft: flag(&raw["isDraft"])?,
        base: string(&raw["baseRefName"])?.to_owned(),
        head: string(&raw["headRefName"])?.to_owned(),
        head_oid: sha.to_owned(),
        head_repository: optional(&raw["headRepository"]["nameWithOwner"])?,
    })
}

// A count larger than the page signals truncation. A smaller count is invalid.
fn page<T>(
    connection: &Value,
    limit: usize,
    parse: impl FnMut(&Value) -> Result<T>,
) -> Result<(Vec<T>, u32)> {
    let count = number(&connection["totalCount"])?;
    let nodes = connection["nodes"]
        .as_array()
        .filter(|nodes| nodes.len() <= limit && nodes.len() <= count as usize)
        .ok_or_else(unavailable)?;
    let items = nodes.iter().map(parse).collect::<Result<Vec<_>>>()?;
    Ok((items, count))
}

fn check(raw: &Value) -> Result<PullCheck> {
    match string(&raw["__typename"])? {
        "CheckRun" => Ok(PullCheck {
            name: string(&raw["name"])?.to_owned(),
            status: string(&raw["status"])?.to_owned(),
            conclusion: optional(&raw["conclusion"])?,
        }),
        "StatusContext" => Ok(PullCheck {
            name: string(&raw["context"])?.to_owned(),
            status: string(&raw["state"])?.to_owned(),
            conclusion: None,
        }),
        _ => Err(unavailable()),
    }
}

fn review(raw: &Value) -> Result<ReviewThread> {
    let (comments, comment_count) = page(&raw["comments"], 5, |node| {
        Ok(ReviewComment {
            author: optional(&node["author"]["login"])?,
            body: string(&node["body"])?.to_owned(),
        })
    })?;
    Ok(ReviewThread {
        path: string(&raw["path"])?.to_owned(),
        line: if raw["line"].is_null() {
            None
        } else {
            Some(number(&raw["line"])?)
        },
        resolved: flag(&raw["isResolved"])?,
        outdated: flag(&raw["isOutdated"])?,
        comments,
        comment_count,
    })
}

pub(super) fn check_repository(repo: &Value, expected: &str) -> Result<()> {
    if !string(&repo["nameWithOwner"])?.eq_ignore_ascii_case(expected) {
        return Err(wrong_repo());
    }
    Ok(())
}

pub(super) fn list(repo: &Value, request: &ListPulls) -> Result<PullList> {
    let (pulls, total_count) = page(&repo["pullRequests"], 20, |raw| {
        let entry = pull(&request.repository, raw)?;
        if entry.state != "OPEN"
            || request
                .head
                .as_ref()
                .is_some_and(|head| *head != entry.head)
        {
            return Err(unavailable());
        }
        Ok(entry)
    })?;
    let truncated = pulls.len() < total_count as usize;
    Ok(PullList {
        pulls,
        total_count,
        truncated,
    })
}

pub(super) fn details(repo: &Value, request: &ReadPull) -> Result<PullDetails> {
    let raw = &repo["pullRequest"];
    if raw.is_null() {
        return Err(Error::missing());
    }
    let pull = pull(&request.repository, raw)?;
    let commit = &raw["commits"]["nodes"][0]["commit"];
    if pull.number != request.number || string(&commit["oid"])? != pull.head_oid {
        return Err(stale());
    }
    let (reviews, review_count) = page(&raw["reviewThreads"], 20, review)?;
    let rollup = commit.get("statusCheckRollup").ok_or_else(unavailable)?;
    let (checks, check_count, check_state) = if rollup.is_null() {
        (vec![], 0, None)
    } else {
        let (checks, count) = page(&rollup["contexts"], 50, check)?;
        (checks, count, Some(string(&rollup["state"])?.to_owned()))
    };
    let truncated = reviews.len() < review_count as usize
        || checks.len() < check_count as usize
        || reviews
            .iter()
            .any(|review| review.comments.len() < review.comment_count as usize);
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

pub(super) fn verified_id(repo: &Value, request: &CreatePull) -> Result<String> {
    check_repository(repo, &request.repository)?;
    if !matches!(
        repo["viewerPermission"].as_str(),
        Some("WRITE" | "MAINTAIN" | "ADMIN")
    ) {
        return Err(Error::forbidden());
    }
    if repo["head"]["target"]["oid"] != request.expected_head
        || !repo["base"]["target"]["oid"]
            .as_str()
            .is_some_and(valid_oid)
    {
        return Err(stale());
    }
    let id = string(&repo["id"])?;
    if id.is_empty() || id.len() > 256 {
        return Err(unavailable());
    }
    Ok(id.to_owned())
}

// GitHub creates by branch name, so an intervening push can change the
// resulting commit. Preserve the published pull and expose that difference.
pub(super) fn published(
    created: &Value,
    request: &CreatePull,
    repository_id: &str,
    tag: &str,
) -> Result<PublishedPull> {
    let raw = &created["pullRequest"];
    if created["clientMutationId"] != tag
        || raw["repository"]["id"] != repository_id
        || raw["headRepository"]["id"] != repository_id
        || !string(&raw["repository"]["nameWithOwner"])?.eq_ignore_ascii_case(&request.repository)
        || raw["baseRefName"] != request.base
        || raw["headRefName"] != request.head
    {
        return Err(uncertain());
    }
    let pull = pull(&request.repository, raw)?;
    Ok(PublishedPull {
        head_matches: pull.head_oid == request.expected_head,
        pull,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn distinguish_partial_pages_from_invalid_counts_and_oversize_pages() {
        let partial = json!({"totalCount": 3, "nodes": [1, 2]});
        assert_eq!(page(&partial, 2, number).unwrap(), (vec![1, 2], 3));
        for invalid in [
            json!({"totalCount": 1, "nodes": [1, 2]}),
            json!({"totalCount": 3, "nodes": [1, 2, 3]}),
        ] {
            assert_eq!(
                page(&invalid, 2, number).unwrap_err().code,
                "github_unavailable"
            );
        }
    }
}
