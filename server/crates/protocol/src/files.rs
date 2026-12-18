//! Paths are slash-separated and relative to the project or selected thread checkout.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// List one directory in a project or thread checkout.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ListFiles {
    pub project_id: String,
    /// Select this thread's checkout on its owning device.
    pub thread_id: Option<String>,
    /// Omit to list the root directory. Expand children with another call.
    pub path: Option<String>,
    /// Defaults to 200.
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<usize>,
}

/// A directory or regular file visible to the file API.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum EntryKind {
    Directory,
    File,
}

/// A single project-relative entry in a directory listing.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct FileEntry {
    pub path: String,
    pub kind: EntryKind,
    /// Bytes for a regular file. Null for a directory.
    pub size: Option<u64>,
}

/// A bounded directory listing.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct FileList {
    pub entries: Vec<FileEntry>,
    /// More entries may exist beyond the requested limit or scan budget.
    pub truncated: bool,
}

/// Read one text file from a selected checkout.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ReadFile {
    pub project_id: String,
    pub thread_id: Option<String>,
    pub path: String,
}

/// A file's current text and revision for subsequent operations.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct FileText {
    pub path: String,
    /// UTF-8 without NUL bytes. Limited to 256 KiB.
    pub text: String,
    /// Opaque local revision. Send this with file.write and file.watch.
    pub version: String,
}

/// Search checkout text for a literal string.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SearchFiles {
    pub project_id: String,
    pub thread_id: Option<String>,
    /// Omit to search from the checkout root.
    pub path: Option<String>,
    /// Case-sensitive literal text on a single line, up to 256 UTF-8 bytes.
    pub query: String,
    /// Defaults to 50 matching lines.
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<usize>,
}

/// Location and preview of a matching line.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct FileMatch {
    pub path: String,
    /// One-based line number.
    pub line: usize,
    /// One-based Unicode scalar position of the first match on this line.
    pub column: usize,
    /// A bounded excerpt around the match.
    pub preview: String,
}

/// Bounded results from a single text search.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct FileMatches {
    pub matches: Vec<FileMatch>,
    /// The search stopped at a result, entry, depth or byte limit.
    pub truncated: bool,
}

/// Replace a file only if it still matches the reviewed revision.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct WriteFile {
    pub request_id: String,
    pub project_id: String,
    pub thread_id: Option<String>,
    pub path: String,
    /// Required revision of the existing file. On file_uncertain or file_recovery,
    /// re-read the file and inspect any recovery copy before starting a new save.
    pub version: String,
    /// Complete replacement UTF-8 text, at most 256 KiB without NUL bytes.
    pub text: String,
}

/// Path and new revision of a successfully saved file.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct FileSaved {
    pub path: String,
    pub version: String,
}

/// Compare a file with its last observed revision.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct WatchFile {
    pub project_id: String,
    pub thread_id: Option<String>,
    pub path: String,
    /// Last observed version. Null or omitted means the file was absent.
    pub version: Option<String>,
}

/// File existence and revision at the time of a watch request.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct FileState {
    pub path: String,
    pub exists: bool,
    /// Current revision, or null when the file has been deleted.
    pub version: Option<String>,
    /// Whether the current version differs from the supplied version.
    pub changed: bool,
}
