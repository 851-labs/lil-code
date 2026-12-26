use super::*;
use crate::db::fixtures;
use crate::{db::replica, uid};
use base64::{Engine, engine::general_purpose::STANDARD};
use miso_store::kinds;
use serde_json::json;
use std::collections::BTreeSet;

fn file(owner_id: String, project: &str, bytes: &[u8]) -> Attachment {
    let mut attachment = AttachmentRef {
        attachment_id: String::new(),
        project_id: project.into(),
        owner_id,
        name: "data.txt".into(),
        media_type: Media::Text,
        byte_length: bytes.len(),
    };
    attachment.attachment_id = validation::content_id(&attachment, bytes).unwrap();
    Attachment {
        attachment,
        data_base64: STANDARD.encode(bytes),
    }
}

#[test]
fn signed_but_invalid_files_cannot_commit_a_replica_page() {
    let root = tempfile::tempdir().unwrap();
    let a = Db::open(&root.path().join("a"), "attachment fixture").unwrap();
    let b = Db::open(&root.path().join("b"), "attachment fixture").unwrap();
    let allowed = replica::Authority {
        founder: &a.id(),
        active: BTreeSet::from([a.id(), b.id()]),
        removed: &BTreeSet::new(),
    };
    let p = uid();
    a.put(
        fixtures::PROJECT,
        &p,
        &json!({"projectId":p,"name":"Sample"}),
    )
    .unwrap();
    let original = file(a.id(), &p, b"demo");
    let id = &original.attachment.attachment_id;
    let mut bad = serde_json::to_value(&original).unwrap();
    for (field, replacement) in [
        ("ownerId", json!(b.id())),
        ("projectId", json!(uid())),
        ("byteLength", json!(10)),
        ("name", json!("/private/demo.txt")),
        ("mediaType", json!("image/png")),
        ("path", json!("/private/demo.txt")),
    ] {
        bad["attachment"][field] = replacement;
        a.put(fixtures::ATTACHMENT, id, &bad).unwrap();
        let page = replica::export_allowed(&a, 0, &allowed).unwrap();
        assert!(replica::apply(&b, page, &allowed).is_err());
        assert_eq!(b.revision().unwrap(), 0);
        bad = serde_json::to_value(&original).unwrap();
    }
    bad["dataBase64"] = json!(STANDARD.encode("fake"));
    a.put(fixtures::ATTACHMENT, id, &bad).unwrap();
    assert!(
        replica::apply(
            &b,
            replica::export_allowed(&a, 0, &allowed).unwrap(),
            &allowed
        )
        .is_err()
    );
    assert_eq!(b.revision().unwrap(), 0);
    let malformed = file(a.id(), &p, b"\xff");
    let raw = serde_json::to_string(&malformed).unwrap();
    assert!(validate_record(&malformed.attachment.attachment_id, &a.id(), &raw).is_err());
    a.put(kinds::ATTACHMENT, id, &original).unwrap();
    let page = replica::export_allowed(&a, 0, &allowed).unwrap();
    assert_eq!(replica::apply(&b, page.clone(), &allowed).unwrap(), 2);
    assert_eq!(replica::apply(&b, page, &allowed).unwrap(), 0);
}

#[test]
fn history_requires_matching_project_metadata_and_arrival_of_the_signed_file() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("state"), "attachment fixture").unwrap();
    let p = uid();
    let data = file(db.id(), &p, b"hello");
    let t: Thread = serde_json::from_value(json!({"threadId":"t","turnId":"u","projectId":p,
        "ownerId":db.id(),"title":"Test","agent":"fake","location":{"kind":"local"},
        "status":"completed","updatedAt":1,"access":"read"}))
    .unwrap();
    let mut item = Entry {
        thread_id: t.thread_id.clone(),
        owner_id: db.id(),
        turn_id: t.turn_id.clone(),
        entry_id: uid(),
        position: 1,
        kind: EntryContent::Message(miso_protocol::Message {
            role: miso_protocol::Role::User,
            phase: None,
            text: "review".into(),
            attachments: vec![data.attachment.clone()],
        }),
    };
    validate_entry(&item).unwrap();
    let visible = |item: &Entry| {
        let mut items = [item.clone()];
        resolve_history(&db, &t, &mut items).unwrap();
        !items[0].message().unwrap().attachments.is_empty()
    };
    assert!(!visible(&item));
    db.put(kinds::ATTACHMENT, &data.attachment.attachment_id, &data)
        .unwrap();
    assert!(visible(&item));
    let EntryContent::Message(m) = &mut item.kind else {
        unreachable!()
    };
    m.role = miso_protocol::Role::Assistant;
    assert!(validate_entry(&item).is_err());
    let EntryContent::Message(m) = &mut item.kind else {
        unreachable!()
    };
    m.role = miso_protocol::Role::User;
    m.attachments.push(data.attachment.clone());
    assert!(validate_entry(&item).is_err());
    let EntryContent::Message(m) = &mut item.kind else {
        unreachable!()
    };
    m.attachments.truncate(1);
    m.attachments[0].name = "forged.txt".into();
    assert!(!visible(&item));
    let different = file(db.id(), &uid(), b"private");
    db.put(
        kinds::ATTACHMENT,
        &different.attachment.attachment_id,
        &different,
    )
    .unwrap();
    let EntryContent::Message(m) = &mut item.kind else {
        unreachable!()
    };
    m.attachments[0] = different.attachment;
    assert!(!visible(&item));
}

#[test]
fn signed_id_covers_the_v1_tuple_then_the_original_bytes() {
    let owner = "a".repeat(64);
    let project = uid();
    let input = file(owner.clone(), &project, b"hello");
    let payload =
        format!(r#"["lil-code/attachment/1","{owner}","{project}","data.txt","text/plain"]hello"#);
    assert_eq!(
        input.attachment.attachment_id,
        blake3::hash(payload.as_bytes()).to_hex().as_str()
    );
}

#[test]
fn equal_encoded_lengths_can_straddle_the_decoded_byte_limit() {
    for (media, limit) in [
        (Media::Text, 64 * 1024),
        (Media::Png, 512 * 1024),
        (Media::Jpeg, 512 * 1024),
    ] {
        let exact = STANDARD.encode(vec![1; limit]);
        let over = STANDARD.encode(vec![1; limit + 1]);
        assert_eq!(exact.len(), over.len());
        assert_eq!(media::decode(media, &exact).unwrap().len(), limit);
        assert!(media::decode(media, &over).is_err());
    }
}

#[test]
fn turn_limits_apply_to_all_references_and_to_text_separately() {
    let project = uid();
    let reference = |id: &str, media_type, byte_length| AttachmentRef {
        attachment_id: id.repeat(64),
        project_id: project.clone(),
        owner_id: "e".repeat(64),
        name: "sample".into(),
        media_type,
        byte_length,
    };
    let mut refs = [
        reference("a", Media::Text, 64 * 1024),
        reference("b", Media::Text, 64 * 1024),
        reference("c", Media::Png, 512 * 1024),
        reference("d", Media::Jpeg, 128 * 1024),
    ];
    validation::check_refs(&refs).unwrap();
    refs[3].byte_length += 1;
    assert_eq!(
        validation::check_refs(&refs).unwrap_err().message,
        "Turn exceeds attachment budget"
    );
    refs[3] = reference("d", Media::Text, 1);
    assert_eq!(
        validation::check_refs(&refs).unwrap_err().message,
        "Turn exceeds attachment budget"
    );
}

#[test]
fn expanded_prompt_preserves_text_spacing_and_reference_order() {
    let mut inputs = Inputs {
        prompt: "Review".into(),
        ..Inputs::default()
    };
    let project = uid();
    for text in ["one\n", "two ✨"] {
        let message = file("a".repeat(64), &project, text.as_bytes());
        let expected = message.attachment.attachment_id.clone();
        inputs.push("fake", message, text.as_bytes()).unwrap();
        assert_eq!(inputs.refs.last().unwrap().attachment_id, expected);
    }
    assert_eq!(
        inputs.prompt,
        "Review\n\n[Text attachment: data.txt]\none\n\n\n[Text attachment: data.txt]\ntwo ✨"
    );
    assert!(inputs.image_urls.is_empty());
}

#[test]
fn credential_rotation_rechecks_previously_accepted_names_and_bytes() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("state"), "attachment fixture").unwrap();
    let name = "fixture-marker.txt";
    let body = STANDARD.encode(b"contains fixture-marker in the text");
    let clean = STANDARD.encode(b"clean text");
    let check = |name: &str, encoded: &str| checked_bytes(&db, name, Media::Text, encoded);
    check(name, &body).unwrap();
    db.put(
        fixtures::ACCOUNT,
        "credential:fixture",
        &json!({"credential":"fixture-marker"}),
    )
    .unwrap();
    assert!(check(name, &clean).is_err());
    assert!(check("ok.txt", &body).is_err());
    check("ok.txt", &clean).unwrap();
    db.put(
        fixtures::ACCOUNT,
        "credential:fixture",
        &json!({"credential":"replacement-marker"}),
    )
    .unwrap();
    check(name, &body).unwrap();
}
