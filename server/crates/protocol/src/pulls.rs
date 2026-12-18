//! Owner-only GitHub operations. Credentials, remote URLs, local paths and
//! unfiltered provider responses never enter these protocol types.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Request pull requests for a repository and optional source branch.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ListPulls {
    pub project_id: String,
    pub thread_id: Option<String>,
    pub repository: String,
    /// Optional source branch. Compare headRepository to distinguish forks.
    pub head: Option<String>,
}

/// A bounded list of pull requests and the total result count.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct PullList {
    pub pulls: Vec<Pull>,
    pub total_count: u32,
    pub truncated: bool,
}

/// Select a pull request by repository and number.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ReadPull {
    pub project_id: String,
    pub thread_id: Option<String>,
    /// Expected github.com owner/repository, checked against origin.
    pub repository: String,
    #[schemars(range(min = 1, max = 2147483647))]
    pub number: u32,
}

/// Publish a pull request for an already pushed and reviewed commit.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct CreatePull {
    pub request_id: String,
    pub project_id: String,
    pub thread_id: Option<String>,
    /// Expected github.com owner/repository, checked against origin.
    pub repository: String,
    /// Current, already-pushed branch. Never pushed by this operation.
    pub head: String,
    pub base: String,
    /// Full reviewed commit ID on the local and remote head branch.
    pub expected_head: String,
    pub title: String,
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    /// Must be explicitly true to publish on GitHub.
    pub publish: bool,
}

/// Summary of a GitHub pull request and its head revision.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Pull {
    pub repository: String,
    pub number: u32,
    pub url: String,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub base: String,
    pub head: String,
    pub head_repository: Option<String>,
    pub head_oid: String,
}

/// The published pull request and the result of checking its head.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct PublishedPull {
    pub pull: Pull,
    /// Compare the commit returned by GitHub to the reviewed SHA.
    /// A false result means a pull request exists but needs another review.
    pub head_matches: bool,
}

/// Status of a check reported for a pull request.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct PullCheck {
    pub name: String,
    pub status: String,
    pub conclusion: Option<String>,
}

/// Author and text of a pull request review comment.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ReviewComment {
    pub author: Option<String>,
    pub body: String,
}

/// Related review comments at a location in a change.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ReviewThread {
    pub path: String,
    pub line: Option<u32>,
    pub resolved: bool,
    pub outdated: bool,
    pub comments: Vec<ReviewComment>,
    pub comment_count: u32,
}

/// Pull request body, status checks and review conversations.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct PullDetails {
    pub pull: Pull,
    pub body: String,
    pub review_decision: Option<String>,
    /// Absent if GitHub supplies no status rollup for this commit.
    pub check_state: Option<String>,
    pub checks: Vec<PullCheck>,
    pub check_count: u32,
    pub reviews: Vec<ReviewThread>,
    pub review_count: u32,
    /// At least one page of results was shortened.
    pub truncated: bool,
}
