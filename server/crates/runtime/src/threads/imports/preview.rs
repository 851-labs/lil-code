//! The approved digest covers exactly the text shown to the owner. Native
//! IDs and local paths are only used for matching, filtering and hashing.

use super::{format_error, transcript};
use crate::{Error, Result};
use miso_protocol::{ImportOrigin, PreviewSession, SessionPreview};
use std::path::Path;
use zeroize::{Zeroize, Zeroizing};

const MAX_MESSAGES: usize = 1024;
const MAX_TEXT: usize = 512 * 1024;
const REDACTED: &str = "[Sensitive message omitted]";

pub(super) fn build(
    input: &PreviewSession,
    directory: &str,
    home: &Path,
    body: &str,
) -> Result<SessionPreview> {
    let (id, mut messages) = transcript::parse(body, input.source, directory)?;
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
            || message.text.contains(directory)
            || home.to_str().is_some_and(|h| message.text.contains(h))
            || sensitive(&message.text)
        {
            message.text.zeroize();
            message.text.push_str(REDACTED);
            redacted_messages += 1;
        }
    }

    // These inputs are stable across devices and requests. The source
    // fingerprint identifies a session, the preview digest a particular edit.
    let fingerprint = blake3::hash(&serde_json::to_vec(&(
        "lil-code/session/1",
        &input.project_id,
        input.source,
        id,
    ))?)
    .to_string();
    let preview_digest = blake3::hash(&serde_json::to_vec(&(
        "miso/preview/1",
        &fingerprint,
        &messages,
        redacted_messages,
    ))?)
    .to_string();

    Ok(SessionPreview {
        origin: ImportOrigin {
            source: input.source,
            fingerprint,
            preview_digest,
            history_only: true,
        },
        messages,
        redacted_messages,
    })
}

fn sensitive(text: &str) -> bool {
    // Deliberately conservative. Arbitrary prose still needs owner review.
    let lower = Zeroizing::new(text.to_ascii_lowercase());
    SENSITIVE_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && !"-_+/".contains(c))
            .any(|word| word.len() >= 40 || word.starts_with("sk-") || word.starts_with("eyj"))
        || lower
            .split_whitespace()
            .any(|word| word.contains("://") && (word.contains('@') || word.contains('?')))
        || text.chars().any(|c| {
            c.is_control() && !matches!(c, '\t' | '\r' | '\n')
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

const SENSITIVE_MARKERS: &[&str] = &[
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
    "miso:1:",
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
];
