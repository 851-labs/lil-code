use super::{Filter, MetadataGuard, contains_key, protect_patch};
use crate::{Event, uid};
use lil_code_protocol::{FileChange, Patch};
use serde_json::json;

#[test]
fn metadata_and_text_cannot_complete_each_others_key_fragments() {
    let key = "sample-only-key";
    for first in 1..key.len() {
        let (prefix, suffix) = key.split_at(first);
        let mut guard = MetadataGuard::default();
        assert!(!guard.allows(key, [prefix, suffix]));
        assert!(guard.allows(key, [prefix]));
        assert!(!guard.allows(key, [suffix]));
        for next in 0..suffix.len() {
            let mut guard = MetadataGuard::default();
            assert!(guard.allows(key, [prefix]));
            let (mut a, mut b) = (suffix[..next].to_owned(), suffix[next..].to_owned());
            guard.output(key, &mut a);
            guard.output(key, &mut b);
            assert_eq!(b, "[redacted]");
        }
        let mut guard = MetadataGuard::default();
        guard.output(key, &mut prefix.to_owned());
        assert!(!guard.allows(key, [suffix]));
    }
}

#[test]
fn redact_before_storage_across_every_chunk_boundary() {
    let key = r#"fixture-"key\part"#;
    let message = format!("🖥 {key} {key} tail fixt");
    for split in 0..=message.len() {
        if !message.is_char_boundary(split) {
            continue;
        }
        let mut f = Filter::default();
        let mut events = f.feed(key, false, &message[..split]);
        events.extend(f.feed(key, true, &message[split..]));
        events.extend(f.finish(key));
        let filtered: String = events
            .into_iter()
            .map(|event| match event {
                Event::Text(s) | Event::Tool(s) => s,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(filtered, "🖥 [redacted] [redacted] tail fixt");
    }
    assert!(contains_key(&json!({"contents":[{"value":key}]}), key));
    assert!(!contains_key(&json!({"safe":true}), key));
}
#[test]
fn preserve_tool_boundaries_while_redacting_across_roles() {
    let key = "local-key";
    type Parts<'a> = &'a [(bool, &'a str)];
    let cases: &[(Parts<'_>, Parts<'_>)] = &[
        (
            &[(true, "tool"), (false, "answer")],
            &[(true, "tool"), (false, "answer")],
        ),
        (
            &[(true, "tool"), (true, "other tool")],
            &[(true, "tool"), (true, "other tool")],
        ),
        (
            &[
                (true, "tool"),
                (true, "oc"),
                (false, "al-"),
                (true, "key done"),
            ],
            &[(true, "too[redacted]"), (true, " done")],
        ),
        (
            &[(false, "l"), (true, "oc"), (false, "al")],
            &[(false, "l"), (true, "oc"), (false, "al")],
        ),
    ];
    for (input, expected) in cases {
        let mut filter = Filter::default();
        let mut events = Vec::new();
        for &(tool, text) in *input {
            events.extend(filter.feed(key, tool, text));
        }
        events.extend(filter.finish(key));
        let actual: Vec<_> = events
            .iter()
            .map(|v| match v {
                Event::Tool(s) => (true, s.as_str()),
                Event::Text(s) => (false, s.as_str()),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(&actual, expected);
    }
}

#[test]
fn repeated_key_prefixes_match_whole_string_redaction() {
    for (key, text) in [
        ("aaab", "aaaaabaaabaaabaaaabaaa"),
        ("aba", "abababa [aba]aba ab"),
        ("x", "xxzzxx"),
    ] {
        for first in 0..=text.len() {
            for second in first..=text.len() {
                let mut f = Filter::default();
                let mut events = f.feed(key, true, &text[..first]);
                events.extend(f.feed(key, false, &text[first..second]));
                events.extend(f.feed(key, true, &text[second..]));
                events.extend(f.finish(key));
                let output: String = events
                    .into_iter()
                    .map(|e| match e {
                        Event::Text(text) | Event::Tool(text) => text,
                        _ => unreachable!(),
                    })
                    .collect();
                assert_eq!(output, text.replace(key, "[redacted]"), "{first} {second}");
            }
        }
    }
}

#[test]
fn saved_review_with_credential_in_path_or_text_is_unavailable() {
    let marker = "local-test-marker";
    for (path, body) in [(marker, "text"), ("file", marker)] {
        let mut patch = Patch {
            thread_id: uid(),
            turn_id: uid(),
            owner_id: uid(),
            available: true,
            omitted: false,
            preexisting: vec![path.into()],
            files: vec![FileChange {
                path: path.into(),
                status: "modified".into(),
                patch: body.into(),
                truncated: false,
            }],
        };
        protect_patch(&mut patch, marker);
        assert!(!patch.available);
        assert!(!serde_json::to_string(&patch).unwrap().contains(marker));
    }
}
