//! Git, worktrees, change review and pull requests.

use super::{
    Method,
    Permission::{Owner, Scoped},
};
use crate::{
    Ack, CreatePull, GitBranchChange, GitBranches, GitCommit, GitCommitted, GitQuery, GitSelection,
    GitStatus, ListPulls, ManagedList, ManagedQuery, Patch, PreviewRestore, PublishedPull,
    PullDetails, PullList, ReadPull, RemoveTree, RestoreFile, RestorePreview, Review, Scope,
};
use serde_json::json;

pub const CHANGES_DIFF: Method<Review, Patch> = Method::query(
    "changes.diff",
    Scoped(Scope::Read),
    "Read a saved patch after a turn",
    || json!({"threadId": "t1"}),
);

pub const CHANGES_PREVIEW: Method<PreviewRestore, RestorePreview> = Method::query(
    "changes.preview",
    Scoped(Scope::Git),
    "Preview reverting one reviewed file",
    || {
        json!({
            "projectId": "p1",
            "threadId": "t1",
            "turnId": "u1",
            "path": "demo.txt"
        })
    },
);

pub const CHANGES_RESTORE: Method<RestoreFile, Ack> = Method::mutation(
    "changes.restore",
    Scoped(Scope::Git),
    "Restore the reviewed working file after checking its state",
    || {
        json!({
            "requestId": "restore-1",
            "projectId": "p1",
            "threadId": "t1",
            "turnId": "u1",
            "path": "demo.txt",
            "expectedState": "s1"
        })
    },
);

pub const GIT_BRANCH_CREATE: Method<GitBranchChange, Ack> = Method::mutation(
    "git.branch.create",
    Scoped(Scope::Git),
    "Create a local branch at HEAD without switching",
    || {
        json!({
            "requestId": "gc1",
            "projectId": "p1",
            "expectedState": "STATE",
            "name": "topic"
        })
    },
);

pub const GIT_BRANCH_LIST: Method<GitQuery, GitBranches> = Method::query(
    "git.branch.list",
    Scoped(Scope::Git),
    "List local branches and tips",
    || json!({"projectId": "p1"}),
);

pub const GIT_BRANCH_SWITCH: Method<GitBranchChange, Ack> = Method::mutation(
    "git.branch.switch",
    Scoped(Scope::Git),
    "Switch a clean checkout to a local branch",
    || {
        json!({
            "requestId": "gs1",
            "projectId": "p1",
            "expectedState": "STATE",
            "name": "topic"
        })
    },
);

pub const GIT_COMMIT: Method<GitCommit, GitCommitted> = Method::mutation(
    "git.commit",
    Scoped(Scope::Git),
    "Commit the reviewed index locally with an explicit identity",
    || {
        json!({
            "requestId": "gc2",
            "projectId": "p1",
            "expectedState": "STATE",
            "message": "Update docs",
            "authorName": "Example",
            "authorEmail": "example@example.invalid"
        })
    },
);

pub const GIT_STAGE: Method<GitSelection, Ack> = Method::mutation(
    "git.stage",
    Scoped(Scope::Git),
    "Stage only the selected paths",
    || {
        json!({
            "requestId": "gs2",
            "projectId": "p1",
            "expectedState": "STATE",
            "paths": ["README.md"]
        })
    },
);

pub const GIT_STATUS: Method<GitQuery, GitStatus> = Method::query(
    "git.status",
    Scoped(Scope::Git),
    "Inspect the local checkout and review its staged patch",
    || json!({"projectId": "p1"}),
);

pub const GIT_UNSTAGE: Method<GitSelection, Ack> = Method::mutation(
    "git.unstage",
    Scoped(Scope::Git),
    "Unstage selected paths without changing working files",
    || {
        json!({
            "requestId": "gu1",
            "projectId": "p1",
            "expectedState": "STATE",
            "paths": ["README.md"]
        })
    },
);

pub const PULL_CREATE: Method<CreatePull, PublishedPull> = Method::mutation(
    "pull.create",
    Owner,
    "Open a GitHub pull request from an already-pushed reviewed branch",
    || {
        json!({
            "requestId": "pr1",
            "projectId": "p1",
            "repository": "example/sample",
            "base": "main",
            "head": "topic",
            "expectedHead": "0123456789abcdef0123456789abcdef01234567",
            "title": "Publish reviewed change",
            "draft": true,
            "publish": true
        })
    },
);

pub const PULL_LIST: Method<ListPulls, PullList> = Method::query(
    "pull.list",
    Owner,
    "List recent open GitHub pull requests",
    || json!({"projectId": "p1", "repository": "example/sample"}),
);

pub const PULL_READ: Method<ReadPull, PullDetails> = Method::query(
    "pull.read",
    Owner,
    "Inspect a GitHub pull request, checks and review comments",
    || json!({"projectId": "p1", "repository": "example/sample", "number": 42}),
);

pub const WORKTREE_LIST: Method<ManagedQuery, ManagedList> = Method::query(
    "worktree.list",
    Scoped(Scope::Git),
    "Inspect managed worktrees on this host",
    || json!({"projectId": "p1"}),
);

pub const WORKTREE_REMOVE: Method<RemoveTree, Ack> = Method::mutation(
    "worktree.remove",
    Scoped(Scope::Git),
    "Remove one verified clean inactive worktree",
    || {
        json!({
            "requestId": "cleanup-1",
            "projectId": "p1",
            "threadId": "t1",
            "expectedState": "s1"
        })
    },
);
