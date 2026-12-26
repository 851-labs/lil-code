//! Keep credentials out of durable text, metadata, approvals and patches.
//! Only a successful provider may flush unresolved prefixes as plain text.

use super::Event;
use miso_protocol::{MessagePhase, Patch};
use serde_json::Value;
use zeroize::Zeroizing;

pub(super) fn protect_patch(patch: &mut Patch, key: &str) {
    if !key.is_empty()
        && (patch
            .files
            .iter()
            .any(|file| file.path.contains(key) || file.patch.contains(key))
            || patch.preexisting.iter().any(|path| path.contains(key)))
    {
        patch.preexisting.clear();
        patch.files.clear();
        patch.available = false;
    }
}

pub(super) fn contains_key(value: &Value, key: &str) -> bool {
    match value {
        Value::String(s) => s.contains(key),
        Value::Array(values) => values.iter().any(|v| contains_key(v, key)),
        Value::Object(entries) => entries
            .iter()
            .any(|(k, v)| k.contains(key) || contains_key(v, key)),
        _ => false,
    }
}

/// Length of the longest proper key prefix at the end of a visible fragment.
/// Provider keys are ASCII, so every prefix length is a UTF-8 boundary.
fn prefix_len(key: &str, text: &str) -> usize {
    (1..=text.len().min(key.len().saturating_sub(1)))
        .rev()
        .find(|&n| text.ends_with(&key[..n]))
        .unwrap_or(0)
}

/// Provider text can contain a key split across events. Only keep the lengths
/// of unresolved key prefixes, with the originating event for every byte.
/// A held fragment keeps its original Codex message and phase.
#[derive(Default)]
pub(super) struct Filter {
    pending: Vec<Fragment>,
}

struct Fragment {
    origin: Option<(u64, Option<MessagePhase>)>,
    bytes: usize,
}

impl Fragment {
    fn event(&self, text: String) -> Event {
        if let Some((id, phase)) = self.origin {
            Event::Codex(id, phase, text)
        } else {
            Event::Text(text)
        }
    }
}

impl Filter {
    pub(super) fn feed(
        &mut self,
        key: &str,
        origin: Option<(u64, Option<MessagePhase>)>,
        chunk: &str,
    ) -> Vec<Event> {
        debug_assert!(key.is_ascii() && !key.is_empty());
        if chunk.is_empty() {
            return Vec::new();
        }
        let prefix = self.pending.iter().map(|part| part.bytes).sum::<usize>();
        let mut raw = Zeroizing::new(String::from(&key[..prefix]));
        raw.push_str(chunk);
        self.pending.push(Fragment {
            origin,
            bytes: chunk.len(),
        });

        let matches = raw.match_indices(key);
        let offset = matches.clone().last().map_or(0, |(i, _)| i + key.len());
        let held = prefix_len(key, &raw[offset..]);
        let safe = raw.len() - held;
        let mut matches = matches.peekable();
        let mut out = Vec::new();
        let (mut cursor, mut end) = (0, 0);
        self.pending.retain_mut(|part| {
            let mut clean = String::new();
            end += part.bytes;
            let limit = end.min(safe);
            // Put each replacement in the event where the match began.
            // The cursor can pass this event's end when a match spans events.
            while let Some((at, _)) = matches.next_if(|&(at, _)| at < limit) {
                clean.push_str(&raw[cursor..at]);
                clean.push_str("[redacted]");
                cursor = at + key.len();
            }
            if cursor < limit {
                clean.push_str(&raw[cursor..limit]);
                cursor = limit;
            }
            part.bytes = part.bytes.min(end - limit);
            // Emit the safe part before a plan, tool or question can follow it.
            if !clean.is_empty() {
                out.push(part.event(clean));
            }
            part.bytes > 0
        });
        out
    }

    pub(super) fn finish(self, key: &str) -> impl Iterator<Item = Event> {
        let mut start = 0;
        self.pending.into_iter().map(move |part| {
            let text = key[start..start + part.bytes].to_owned();
            start += part.bytes;
            part.event(text)
        })
    }
}

// A client may concatenate visible fields in a plan, or interleave those
// fields with transcript fragments. Track both orders without retaining key
// bytes. Reject a whole question rather than silently altering its options.
#[derive(Default)]
pub(super) struct MetadataGuard {
    fields: usize,
    mixed: usize,
    from_field: bool,
}

impl MetadataGuard {
    pub(super) fn allows(
        &mut self,
        key: &str,
        values: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> bool {
        let mut fields = Zeroizing::new(String::from(&key[..self.fields]));
        for value in values {
            fields.push_str(value.as_ref());
        }
        let mut mixed = Zeroizing::new(String::from(&key[..self.mixed]));
        mixed.push_str(&fields[self.fields..]);
        if fields.contains(key) || mixed.contains(key) {
            return false;
        }
        self.fields = prefix_len(key, &fields);
        self.mixed = prefix_len(key, &mixed);
        self.from_field = self.mixed > 0;
        true
    }

    pub(super) fn output(&mut self, key: &str, text: &mut String) {
        // Filter handles consecutive text fragments. Intercept only a
        // match that began in a preceding tool, plan or question.
        let mut mixed = Zeroizing::new(String::from(&key[..self.mixed]));
        mixed.push_str(text);
        if self.from_field
            && let Some(at) = mixed.find(key)
            && at < self.mixed
        {
            text.replace_range(..at + key.len() - self.mixed, "[redacted]");
            self.mixed = prefix_len(key, text);
            self.from_field = false;
        } else {
            self.mixed = prefix_len(key, &mixed);
            self.from_field &= self.mixed > text.len();
        }
    }
}

#[cfg(test)]
mod tests;
