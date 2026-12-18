//! Projects and guarded file access.

use super::{
    Method,
    Permission::{Owner, Scoped},
};
use crate::{
    Bind, Empty, FileList, FileMatches, FileSaved, FileState, FileText, ListFiles, ProjectId,
    ProjectUpdate, Projects, ReadFile, Register, Scope, SearchFiles, WatchFile, WriteFile,
};
use serde_json::json;

pub const FILE_LIST: Method<ListFiles, FileList> = Method::query(
    "file.list",
    Scoped(Scope::FileRead),
    "List one checkout directory",
    || json!({"projectId": "p1", "path": "src"}),
);

pub const FILE_READ: Method<ReadFile, FileText> = Method::query(
    "file.read",
    Scoped(Scope::FileRead),
    "Read a versioned UTF-8 file",
    || json!({"projectId": "p1", "path": "src/lib.rs"}),
);

pub const FILE_SEARCH: Method<SearchFiles, FileMatches> = Method::query(
    "file.search",
    Scoped(Scope::FileRead),
    "Find lines containing literal text",
    || json!({"projectId": "p1", "query": "fn main"}),
);

pub const FILE_WATCH: Method<WatchFile, FileState> = Method::query(
    "file.watch",
    Scoped(Scope::FileRead),
    "Poll a text file for changes since a known version",
    || {
        json!({
            "projectId": "p1",
            "path": "src/lib.rs",
            "version": "VERSION_FROM_READ"
        })
    },
);

pub const FILE_WRITE: Method<WriteFile, FileSaved> = Method::mutation(
    "file.write",
    Scoped(Scope::FileWrite),
    "Replace an existing text file at a known version",
    || {
        json!({
            "requestId": "save-1",
            "projectId": "p1",
            "path": "src/lib.rs",
            "version": "VERSION_FROM_READ",
            "text": "pub mod api;\n"
        })
    },
);

pub const PROJECT_BIND: Method<Bind, ProjectId> = Method::mutation(
    "project.bind",
    Owner,
    "Set this device's project path and trust",
    || {
        json!({
            "requestId": "r4",
            "projectId": "p1",
            "path": "/tmp/demo",
            "trusted": true
        })
    },
);

pub const PROJECT_LIST: Method<Empty, Projects> = Method::query(
    "project.list",
    Scoped(Scope::Read),
    "List projects with local paths and trust",
    || json!({}),
);

pub const PROJECT_REGISTER: Method<Register, ProjectId> = Method::mutation(
    "project.register",
    Owner,
    "Register an existing local folder",
    || json!({"requestId": "r3", "path": "/tmp/demo", "trusted": true}),
);

pub const PROJECT_UPDATE: Method<ProjectUpdate, ProjectId> = Method::mutation(
    "project.update",
    Owner,
    "Rename a project",
    || json!({"requestId": "r5", "projectId": "p1", "name": "Demo"}),
);
