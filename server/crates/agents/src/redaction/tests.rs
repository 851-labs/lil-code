use super::{Filter, MetadataGuard, contains_key};
use crate::Event;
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
        let mut events = f.feed(key, None, &message[..split]);
        events.extend(f.feed(key, Some((1, None)), &message[split..]));
        events.extend(f.finish(key));
        let filtered: String = events
            .into_iter()
            .map(|event| match event {
                Event::Text(s) | Event::Codex(_, _, s) => s,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(filtered, "🖥 [redacted] [redacted] tail fixt");
    }
    assert!(contains_key(&json!({"contents":[{"value":key}]}), key));
    assert!(!contains_key(&json!({"safe":true}), key));
}
#[test]
fn preserve_message_boundaries_while_redacting_across_phases() {
    let key = "local-key";
    type Parts<'a> = &'a [(bool, &'a str)];
    let cases: &[(Parts<'_>, Parts<'_>)] = &[
        (
            &[(true, "tool"), (false, "answer")],
            &[(true, "too"), (true, "l"), (false, "answer")],
        ),
        (
            &[(true, "tool"), (true, "other tool")],
            &[(true, "too"), (true, "l"), (true, "other too"), (true, "l")],
        ),
        (
            &[
                (true, "tool"),
                (true, "oc"),
                (false, "al-"),
                (true, "key done"),
            ],
            &[(true, "too"), (true, "[redacted]"), (true, " done")],
        ),
        (
            &[(false, "l"), (true, "oc"), (false, "al")],
            &[(false, "l"), (true, "oc"), (false, "al")],
        ),
    ];
    for (input, expected) in cases {
        let mut filter = Filter::default();
        let mut events = Vec::new();
        for &(codex, text) in *input {
            events.extend(filter.feed(key, codex.then_some((1, None)), text));
        }
        events.extend(filter.finish(key));
        let actual: Vec<_> = events
            .iter()
            .map(|v| match v {
                Event::Codex(_, _, s) => (true, s.as_str()),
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
                let mut events = f.feed(key, Some((1, None)), &text[..first]);
                events.extend(f.feed(key, None, &text[first..second]));
                events.extend(f.feed(key, Some((1, None)), &text[second..]));
                events.extend(f.finish(key));
                let output: String = events
                    .into_iter()
                    .map(|e| match e {
                        Event::Text(text) | Event::Codex(_, _, text) => text,
                        _ => unreachable!(),
                    })
                    .collect();
                assert_eq!(output, text.replace(key, "[redacted]"), "{first} {second}");
            }
        }
    }
}
