//! Paths are slash-separated and relative to the project or selected thread checkout.
use super::{Deserialize, JsonSchema, Serialize};

model!(ListFiles {
    project_id: String,
    /// Select this thread's checkout on its owning device.
    thread_id: Option<String>,
    /// Omit to list the root directory. Expand children with another call.
    path: Option<String>,
    /// Defaults to 200.
    #[schemars(range(min = 1, max = 500))]
    limit: Option<usize>
});

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Directory,
    File,
}
model!(FileEntry {
    path: String,
    kind: EntryKind,
    /// Bytes for a regular file. Null for a directory.
    size: Option<u64>
});
model!(FileList {
    entries: Vec<FileEntry>,
    /// More entries may exist beyond the requested limit or scan budget.
    truncated: bool
});

model!(ReadFile {
    project_id: String,
    thread_id: Option<String>,
    path: String
});
model!(FileText {
    path: String,
    /// UTF-8 without NUL bytes. Limited to 256 KiB.
    text: String,
    /// Opaque local revision. Send this with file.write and file.watch.
    version: String
});

model!(SearchFiles {
    project_id: String,
    thread_id: Option<String>,
    /// Omit to search from the checkout root.
    path: Option<String>,
    /// Case-sensitive literal text on a single line, up to 256 UTF-8 bytes.
    query: String,
    /// Defaults to 50 matching lines.
    #[schemars(range(min = 1, max = 100))]
    limit: Option<usize>
});
model!(FileMatch {
    path: String,
    /// One-based line number.
    line: usize,
    /// One-based Unicode scalar position of the first match on this line.
    column: usize,
    /// A bounded excerpt around the match.
    preview: String
});
model!(FileMatches {
    matches: Vec<FileMatch>,
    /// The search stopped at a result, entry, depth or byte limit.
    truncated: bool
});

model!(WriteFile {
    request_id: String,
    project_id: String,
    thread_id: Option<String>,
    path: String,
    /// Required revision of the existing file. Re-read after a conflict.
    version: String,
    /// Complete replacement UTF-8 text, at most 256 KiB without NUL bytes.
    text: String
});
model!(FileSaved {
    path: String,
    version: String
});

model!(WatchFile {
    project_id: String,
    thread_id: Option<String>,
    path: String,
    /// Last observed version. Null or omitted means the file was absent.
    version: Option<String>
});
model!(FileState {
    path: String,
    exists: bool,
    /// Current revision, or null when the file has been deleted.
    version: Option<String>,
    /// Whether the current version differs from the supplied version.
    changed: bool
});
