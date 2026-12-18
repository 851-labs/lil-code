//! Read only the selected JSONL file, never the provider's settings, account,
//! session catalog or referenced files. The shared records are inert text.
use crate::{
    Change,
    api::Call,
    db::Db,
    error::{Error, Result},
    threads::{identity, now},
    uid,
};
use lil_code_protocol::{
    Access, Binding, ImportOrigin, ImportSession, Item, Location, PreviewSession, Project,
    SessionImported, SessionMessage, SessionPreview, SessionSource, Status, Thread, Turn,
};
use rusqlite::OptionalExtension;
use rustix::fs::{Mode, OFlags, open, openat};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};
use zeroize::Zeroizing;

const MAX_FILE: usize = 16 * 1024 * 1024;
const MAX_ROW: usize = 2 * 1024 * 1024;
const MAX_LINES: usize = 32_768;
const MAX_MESSAGES: usize = 1024;
const MAX_TEXT: usize = 512 * 1024;
const REDACTED: &str = "[Sensitive message omitted]";

fn format_error() -> Error {
    Error::invalid("Expected a complete, single supported session in JSONL format")
}

fn source_error() -> Error {
    Error::invalid("Choose an owned .jsonl file without links in the provider session directory")
}

fn stale() -> Error {
    Error::conflict(
        "stale_preview",
        "The session or project changed. Review it again.",
    )
}

fn project_error() -> Error {
    Error::conflict(
        "project_mismatch",
        "Choose the trusted project that owns this session",
    )
}

fn provider(source: SessionSource) -> &'static str {
    match source {
        SessionSource::Codex => "codex",
        SessionSource::Claude => "claude",
    }
}

fn project(db: &Db, id: &str) -> Result<(String, (u64, u64))> {
    db.get::<Project>("project", id)?;
    let binding = db
        .local::<Binding>("binding", id)?
        .ok_or_else(project_error)?;
    if !binding.trusted {
        return Err(Error::conflict("untrusted", "Project requires local trust"));
    }
    let path = Path::new(&binding.path);
    let source = identity(path)?;
    if db.local::<(u64, u64)>("bindingIdentity", id)? != Some(source)
        || path.canonicalize().ok().as_deref() != Some(path)
    {
        return Err(project_error());
    }
    Ok((binding.path, source))
}

pub(crate) struct Selection {
    input: PreviewSession,
    directory: String,
    identity: (u64, u64),
}

pub(crate) struct Draft {
    preview: SessionPreview,
    directory: String,
    identity: (u64, u64),
}

/// Called only after the method's admin grant has been checked. Retries with
/// a receipt must remain possible after the original file is gone.
pub(crate) fn select(db: &Db, method: &str, params: &Value) -> Result<Option<Selection>> {
    let invalid = |_| Error::invalid("Request does not match input schema");
    let input = match method {
        "session.preview" => serde_json::from_value(params.clone()).map_err(invalid)?,
        "session.import" => {
            let i: ImportSession = serde_json::from_value(params.clone()).map_err(invalid)?;
            if db.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM receipts WHERE client='owner' AND request=?)",
                [&i.request_id],
                |r| r.get::<_, bool>(0),
            )? {
                return Ok(None);
            }
            if !i.confirm_shared {
                return Err(Error::invalid(
                    "Confirm sharing the reviewed text with all paired devices",
                ));
            }
            if i.request_id.trim().is_empty()
                || i.request_id.len() > 128
                || blake3::Hash::from_hex(&i.preview_digest).is_err()
            {
                return Err(Error::invalid(
                    "Provide a request ID and the digest from session.preview",
                ));
            }
            PreviewSession {
                project_id: i.project_id,
                source: i.source,
                path: i.path,
            }
        }
        _ => return Ok(None),
    };
    let (directory, identity) = project(db, &input.project_id)?;
    Ok(Some(Selection {
        input,
        directory,
        identity,
    }))
}

/// Resolve path components against already-open directory descriptors. Do
/// not follow links even if a parent is swapped while opening the file.
fn read_file(home: &Path, input: &PreviewSession) -> Result<Zeroizing<String>> {
    let root = match input.source {
        SessionSource::Codex => ".codex/sessions",
        SessionSource::Claude => ".claude/projects",
    };
    let path = Path::new(&input.path);
    if input.path.len() > 4096 || path.extension().is_none_or(|s| s != "jsonl") {
        return Err(source_error());
    }
    let path = if path.is_absolute() {
        let path = path.strip_prefix(home).map_err(|_| source_error())?;
        if !(path.starts_with(root)
            || matches!(input.source, SessionSource::Codex)
                && path.starts_with(".codex/archived_sessions"))
        {
            return Err(source_error());
        }
        path.to_owned()
    } else {
        Path::new(root).join(path)
    };
    let flags =
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let mut fd =
        open(home, flags | OFlags::DIRECTORY, Mode::empty()).map_err(|_| source_error())?;
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err(source_error());
        };
        let flags = if parts.peek().is_some() {
            flags | OFlags::DIRECTORY
        } else {
            flags
        };
        fd = openat(&fd, name, flags, Mode::empty()).map_err(|_| source_error())?;
    }
    let file = File::from(fd);
    let before = file.metadata().map_err(|_| source_error())?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    if !before.is_file()
        || before.nlink() != 1
        || before.uid() != unsafe { libc::geteuid() }
        || before.mode() & 0o022 != 0
    {
        return Err(source_error());
    }
    if before.len() > MAX_FILE as u64 {
        return Err(Error::invalid("Session file exceeds 16 MiB"));
    }
    let mut body = Zeroizing::new(String::new());
    (&file)
        .take(MAX_FILE as u64 + 1)
        .read_to_string(&mut body)
        .map_err(|_| format_error())?;
    let after = file.metadata().map_err(|_| source_error())?;
    if body.len() as u64 != before.len()
        || after.len() != before.len()
        || after.mtime() != before.mtime()
        || after.mtime_nsec() != before.mtime_nsec()
        || after.nlink() != 1
    {
        return Err(stale());
    }
    Ok(body)
}

impl Selection {
    pub(crate) fn read(self) -> Result<Draft> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.parent().is_some())
            .ok_or_else(source_error)?;
        let body = read_file(&home, &self.input)?;
        let rows = body
            .lines()
            .filter(|line| !line.trim().is_empty())
            .enumerate()
            .map(|(i, line)| {
                if i >= MAX_LINES || line.len() > MAX_ROW {
                    return Err(Error::invalid(
                        "Session exceeds the line count or size limit",
                    ));
                }
                serde_json::from_str::<Value>(line).map_err(|_| format_error())
            });
        let (id, mut messages) = match self.input.source {
            SessionSource::Codex => codex(rows, &self.directory)?,
            SessionSource::Claude => claude(rows, &self.directory)?,
        };
        if messages.first().is_none_or(|m| m.role != "user") {
            return Err(format_error());
        }
        if messages.len() > MAX_MESSAGES
            || messages.iter().map(|m| m.text.len()).sum::<usize>() > MAX_TEXT
        {
            return Err(Error::invalid(
                "Session exceeds 1024 messages or 512 KiB of visible text",
            ));
        }
        let mut redacted_messages = 0;
        for message in &mut messages {
            if message.text.contains(&id)
                || message.text.contains(&self.directory)
                || home.to_str().is_some_and(|h| message.text.contains(h))
                || sensitive(&message.text)
            {
                message.text = REDACTED.to_string();
                redacted_messages += 1;
            }
        }
        let source = self.input.source;
        let fingerprint = blake3::hash(&serde_json::to_vec(&(
            "lil-code/session/1",
            self.input.project_id,
            source,
            id,
        ))?)
        .to_string();
        let preview_digest = blake3::hash(&serde_json::to_vec(&(
            "lil-code/preview/1",
            &fingerprint,
            &messages,
            redacted_messages,
        ))?)
        .to_string();
        Ok(Draft {
            preview: SessionPreview {
                origin: ImportOrigin {
                    source,
                    fingerprint,
                    preview_digest,
                    history_only: true,
                },
                messages,
                redacted_messages,
            },
            directory: self.directory,
            identity: self.identity,
        })
    }
}

fn sensitive(text: &str) -> bool {
    // Deliberately conservative. Arbitrary prose still needs owner review.
    let s = text.to_ascii_lowercase();
    [
        "bearer ",
        "authorization:",
        "api_key",
        "api token",
        "authorization ",
        "access token",
        "refresh token",
        "api-key",
        "apikey",
        "access_token",
        "refresh_token",
        "refreshtoken",
        "id_token",
        "accesstoken",
        "password",
        "token=",
        "secret=",
        "set-cookie",
        "api key:",
        "secret:",
        "token:",
        "cookie:",
        "private key",
        "-----begin",
        "ghp_",
        "ghs_",
        "gho_",
        "ghu_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "akia",
        "aiza",
        "file://",
        "passwd",
        "private_key",
        "client_secret",
        "session_token",
        "setenv ",
        "-----end",
        "lil-code:1:",
        "<system>",
        "<environment_details>",
        "<local-command",
        "<subagent",
        "<task-notification>",
        "<user-prompt-submit-hook>",
        "<bash-",
        "<command-",
        "<model_editable_context>",
        "data:image",
        "/users/",
        "/home/",
        "/private/var/",
        ".codex/",
        ".claude/",
        "<environment_context>",
        "<system-reminder>",
        "<ide_",
        "<thinking>",
        "<analysis>",
        "<instructions>",
        "<tool_result>",
    ]
    .iter()
    .any(|marker| s.contains(marker))
        || s.split(|c: char| !c.is_ascii_alphanumeric() && !"-_+/".contains(c))
            .any(|word| word.len() >= 40 || word.starts_with("sk-") || word.starts_with("eyj"))
        || s.split_whitespace()
            .any(|word| word.contains("://") && (word.contains('@') || word.contains('?')))
        || text.chars().any(|c| {
            c.is_control() && !matches!(c, '\t' | '\r' | '\n')
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn string<'a>(row: &'a Value, key: &str) -> Result<&'a str> {
    row[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(format_error)
}

fn uuid(row: &Value, key: &str) -> Result<String> {
    uuid::Uuid::parse_str(string(row, key)?)
        .map(|id| id.to_string())
        .map_err(|_| format_error())
}

fn plain(blocks: &Value, kind: &str) -> Result<String> {
    let mut text = String::new();
    for block in blocks.as_array().ok_or_else(format_error)? {
        if string(block, "type")? == kind {
            text.push_str(block["text"].as_str().ok_or_else(format_error)?);
        }
    }
    Ok(text)
}

// Legacy and paginated rollouts choose different persisted event types.
// Never fall back to raw response_item data (it includes model-only context).
// https://github.com/openai/codex/blob/3acc7769ec599234d775046da8b7b8ff9bd12bd0/codex-rs/rollout/src/policy.rs#L141-L184
// https://github.com/openai/codex/blob/3acc7769ec599234d775046da8b7b8ff9bd12bd0/codex-rs/protocol/src/items.rs#L60-L103
fn codex(
    mut rows: impl Iterator<Item = Result<Value>>,
    cwd: &str,
) -> Result<(String, Vec<SessionMessage>)> {
    let first = rows.next().ok_or_else(format_error)??;
    let meta = &first["payload"];
    if first["type"] != "session_meta"
        || !meta["history_base"].is_null()
        || !meta["subagent_history_start_ordinal"].is_null()
    {
        return Err(format_error());
    }
    let id = uuid(meta, "id")?;
    if string(meta, "cwd")? != cwd {
        return Err(project_error());
    }
    let paginated = match meta.get("history_mode") {
        None => false,
        Some(mode) if mode == "legacy" => false,
        Some(mode) if mode == "paginated" => true,
        _ => return Err(format_error()),
    };
    let mut messages = Vec::new();
    let mut starts = Vec::new();
    for row in rows {
        let row = row?;
        let event = &row["payload"];
        match string(&row, "type")? {
            "session_meta" => return Err(format_error()),
            "turn_context" if !event["cwd"].is_null() && event["cwd"] != cwd => {
                return Err(project_error());
            }
            "event_msg" => {}
            _ => continue,
        }
        let (role, text) = match string(event, "type")? {
            "thread_rolled_back" => {
                let count = event["num_turns"].as_u64().ok_or_else(format_error)?;
                let keep = starts
                    .len()
                    .checked_sub(usize::try_from(count).map_err(|_| format_error())?)
                    .ok_or_else(format_error)?;
                if count > 0 {
                    messages.truncate(starts[keep]);
                    starts.truncate(keep);
                }
                continue;
            }
            "user_message" if !paginated => (
                "user",
                event["message"]
                    .as_str()
                    .ok_or_else(format_error)?
                    .to_owned(),
            ),
            "agent_message" if !paginated && event["moderation"].is_null() => (
                "assistant",
                event["message"]
                    .as_str()
                    .ok_or_else(format_error)?
                    .to_owned(),
            ),
            "item_completed" if paginated => {
                if event["thread_id"] != id {
                    return Err(format_error());
                }
                let item = &event["item"];
                match string(item, "type")? {
                    "UserMessage" => ("user", plain(&item["content"], "text")?),
                    "AgentMessage" if item["moderation"].is_null() => {
                        ("assistant", plain(&item["content"], "Text")?)
                    }
                    _ => continue,
                }
            }
            _ => continue,
        };
        if role == "user" {
            starts.push(messages.len());
            // Keep the turn boundary for image-only prompts. Never merge
            // its answer into the previous user's turn.
            if text.trim().is_empty() {
                messages.push(SessionMessage {
                    role: role.into(),
                    text: "[Non-text input omitted]".into(),
                });
                continue;
            }
        }
        if !text.trim().is_empty() {
            messages.push(SessionMessage {
                role: role.into(),
                text,
            });
        }
    }
    Ok((id, messages))
}

// Follow the newest main branch through parentUuid, never logicalParentUuid
// or every line in file order. Only text blocks are retained. No tool results,
// sidechain/team sessions, synthetic prompts or compaction summaries.
// https://github.com/anthropics/claude-agent-sdk-python/blob/1988d83c66b805b6cb46e9745731fe487549d2a5/src/claude_agent_sdk/_internal/sessions.py#L928-L1053
fn claude(
    rows: impl Iterator<Item = Result<Value>>,
    cwd: &str,
) -> Result<(String, Vec<SessionMessage>)> {
    let mut entries = HashMap::new();
    let mut leaf = None;
    let mut session = None;
    for row in rows {
        let row = row?;
        let role = string(&row, "type")?;
        if !matches!(
            role,
            "user" | "assistant" | "system" | "progress" | "attachment"
        ) {
            continue;
        }
        let key = uuid(&row, "uuid")?;
        let parent = if row["parentUuid"].is_null() {
            None
        } else {
            Some(uuid(&row, "parentUuid")?)
        };
        let mut message = None;
        if matches!(role, "user" | "assistant")
            && [
                "isSidechain",
                "isMeta",
                "isCompactSummary",
                "isApiErrorMessage",
                "isSynthetic",
            ]
            .iter()
            .all(|k| row[*k].is_null() || row[*k] == false)
            && row["teamName"].is_null()
        {
            let sid = uuid(&row, "sessionId")?;
            if session.as_ref().is_some_and(|existing| existing != &sid) {
                return Err(format_error());
            }
            session = Some(sid);
            if string(&row, "cwd")? != cwd {
                return Err(project_error());
            }
            if row["message"]["role"] != role {
                return Err(format_error());
            }
            let content = &row["message"]["content"];
            let mut text = match content.as_str() {
                Some(text) => text.to_owned(),
                None => plain(content, "text")?,
            };
            if role == "user"
                && text.trim().is_empty()
                && content.as_array().is_some_and(|blocks| {
                    blocks
                        .iter()
                        .any(|b| b["type"] == "image" || b["type"] == "document")
                })
            {
                text = "[Non-text input omitted]".into();
            }
            if !text.trim().is_empty() {
                message = Some(SessionMessage {
                    role: role.into(),
                    text,
                });
            }
            leaf = Some(key.clone());
        }
        if entries.insert(key, (parent, message)).is_some() {
            return Err(format_error());
        }
    }
    let mut messages = Vec::new();
    while let Some(id) = leaf {
        // Removing consumed links rejects cycles and truncated chains.
        let (parent, message) = entries.remove(&id).ok_or_else(format_error)?;
        if let Some(m) = message {
            messages.push(m);
        }
        leaf = parent;
    }
    messages.reverse();
    Ok((session.ok_or_else(format_error)?, messages))
}

impl Call<'_> {
    fn reviewed(&mut self, project_id: &str) -> Result<SessionPreview> {
        let draft = self.session.take().ok_or_else(Error::internal)?;
        if project(self.db, project_id)? != (draft.directory, draft.identity) {
            return Err(stale());
        }
        // Never return a stored account key, even split across text blocks.
        // SQLCipher compares in place. No credential leaves the database.
        let joined = Zeroizing::new(
            draft
                .preview
                .messages
                .iter()
                .map(|m| m.text.as_str())
                .collect::<String>(),
        );
        if self.db.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE kind='account' AND id GLOB 'credential:*'
             AND body!='null' AND instr(?1,json_extract(body,'$.credential'))>0)",
            [joined.as_str()],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(Error::invalid(
                "Remove account credentials before importing this session",
            ));
        }
        Ok(draft.preview)
    }

    pub(crate) fn preview_session(&mut self, input: PreviewSession) -> Result<SessionPreview> {
        self.reviewed(&input.project_id)
    }

    pub(crate) fn import_session(&mut self, input: ImportSession) -> Result<SessionImported> {
        let SessionPreview {
            origin, messages, ..
        } = self.reviewed(&input.project_id)?;
        if !input.confirm_shared || origin.preview_digest != input.preview_digest {
            return Err(stale());
        }
        let existing = self
            .db
            .conn
            .query_row(
                "SELECT body FROM records WHERE kind='thread'
                 AND json_extract(body,'$.projectId')=?1
                 AND json_extract(body,'$.imported.fingerprint')=?2 LIMIT 1",
                [&input.project_id, &origin.fingerprint],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if let Some(current) = existing {
            let thread: Thread = serde_json::from_str(&current)?;
            if thread
                .imported
                .is_none_or(|v| v.preview_digest != origin.preview_digest)
            {
                return Err(Error::conflict(
                    "session_changed",
                    "An earlier version of this session has already been imported",
                ));
            }
            return Ok(SessionImported {
                thread_id: thread.thread_id,
                existing: true,
                origin,
            });
        }

        // Children first. Readers on other devices won't see the new thread
        // until its complete set of records has arrived, even across pages.
        let thread_id = uid();
        let owner_id = self.db.id();
        let title = messages[0]
            .text
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(90)
            .collect();
        let mut remaining = &messages[..];
        let mut number = 0;
        let last = loop {
            let split = remaining
                .iter()
                .skip(1)
                .position(|m| m.role == "user")
                .map_or(remaining.len(), |i| i + 1);
            let (parts, tail) = remaining.split_at(split);
            number += 1;
            let turn = Turn {
                thread_id: thread_id.clone(),
                owner_id: owner_id.clone(),
                turn_id: uid(),
                number,
                status: if parts.len() > 1 {
                    Status::Completed
                } else {
                    Status::Interrupted
                },
                error: None,
            };
            self.db.put("turn", &turn.turn_id, &turn)?;
            for (i, m) in parts.iter().enumerate() {
                let item = Item {
                    thread_id: thread_id.clone(),
                    owner_id: owner_id.clone(),
                    turn_id: turn.turn_id.clone(),
                    item_id: uid(),
                    role: m.role.clone(),
                    text: m.text.clone(),
                    position: i as u64 + 1,
                    attachments: vec![],
                };
                self.db.put("item", &item.item_id, &item)?;
            }
            if tail.is_empty() {
                break turn;
            }
            remaining = tail;
        };
        let thread = Thread {
            thread_id: thread_id.clone(),
            project_id: input.project_id.clone(),
            owner_id,
            title,
            agent: provider(origin.source).into(),
            account_id: None,
            model: None,
            effort: None,
            origin: None,
            parent: None,
            location: Location::Local,
            base_commit: None,
            access: Access::Read,
            turn_id: last.turn_id,
            status: last.status,
            updated_at: now(),
            pinned: false,
            archived: false,
            imported: Some(origin.clone()),
            path: None,
        };
        self.db.put("thread", &thread_id, &thread)?;
        self.changed = Some(Change::Project(input.project_id));
        Ok(SessionImported {
            thread_id,
            existing: false,
            origin,
        })
    }
}
