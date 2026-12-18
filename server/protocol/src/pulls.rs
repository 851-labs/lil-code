//! Owner-only GitHub operations. Credentials, remote URLs, local paths and
//! unfiltered provider responses never enter these protocol types.
use super::{Deserialize, JsonSchema, Serialize};

model!(ListPulls {
    project_id: String,
    thread_id: Option<String>,
    repository: String,
    /// Optional source branch. Compare headRepository to distinguish forks.
    head: Option<String>
});
model!(PullList {
    pulls: Vec<Pull>,
    total_count: u32,
    truncated: bool
});

model!(ReadPull {
    project_id: String,
    thread_id: Option<String>,
    /// Expected github.com owner/repository, checked against origin.
    repository: String,
    #[schemars(range(min=1,max=2147483647))]
    number: u32
});

model!(CreatePull {
    request_id: String,
    project_id: String,
    thread_id: Option<String>,
    /// Expected github.com owner/repository, checked against origin.
    repository: String,
    /// Current, already-pushed branch. Never pushed by this operation.
    head: String,
    base: String,
    /// Full reviewed commit ID on the local and remote head branch.
    expected_head: String,
    title: String,
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    /// Must be explicitly true to publish on GitHub.
    publish: bool
});

model!(Pull {
    repository: String,
    number: u32,
    url: String,
    title: String,
    state: String,
    draft: bool,
    base: String,
    head: String,
    head_repository: Option<String>,
    head_oid: String
});
model!(PublishedPull {
    pull: Pull,
    /// Compare the commit returned by GitHub to the reviewed SHA.
    /// A false result means a pull request exists but needs another review.
    head_matches: bool
});
model!(PullCheck {
    name: String,
    status: String,
    conclusion: Option<String>
});
model!(ReviewComment {
    author: Option<String>,
    body: String
});
model!(ReviewThread {
    path: String,
    line: Option<u32>,
    resolved: bool,
    outdated: bool,
    comments: Vec<ReviewComment>,
    comment_count: u32
});
model!(PullDetails {
    pull: Pull,
    body: String,
    review_decision: Option<String>,
    /// Absent if GitHub supplies no status rollup for this commit.
    check_state: Option<String>,
    checks: Vec<PullCheck>,
    check_count: u32,
    reviews: Vec<ReviewThread>,
    review_count: u32,
    /// At least one page of results was shortened.
    truncated: bool
});
