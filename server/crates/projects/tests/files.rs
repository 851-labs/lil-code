//! No server, profile or Git repository is needed for the file API.
use lil_code_projects::{Checkout, Error, identity, safe_patch};
use lil_code_protocol::Patch;
use std::{fs, os::unix::fs::symlink};

#[test]
fn create_never_displaces_a_newer_file_or_follows_a_link() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let dir = root.join("checkout");
    fs::create_dir_all(dir.join("src")).unwrap();
    let checkout = Checkout::open(dir.clone(), identity(&dir).unwrap()).unwrap();
    let saved = checkout.create_file("src/one.txt", "first").unwrap();
    assert_eq!(
        checkout.read_file(&saved.path).unwrap().version,
        saved.version
    );
    assert!(matches!(
        checkout.create_file(&saved.path, "second"),
        Err(Error::FileChanged)
    ));
    symlink(&root, dir.join("alias")).unwrap();
    symlink(root.join("outside"), dir.join("link")).unwrap();
    for path in [
        "alias/outside",
        "../outside",
        "link",
        ".env",
        "src/.git",
        "auth.json",
    ] {
        assert!(checkout.create_file(path, "no").is_err());
    }
    assert!(checkout.create_file("bad.txt", "\0").is_err());
    assert!(!root.join("outside").exists());
    assert_eq!(
        fs::read_to_string(dir.join("src/one.txt")).unwrap(),
        "first"
    );
    assert_eq!(fs::read_dir(dir.join("src")).unwrap().count(), 1);
}

#[test]
fn reader_search_and_writer_share_one_visible_tree() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let dir = root.join("checkout");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/one.txt"), "α match\nmatch again\n").unwrap();
    fs::write(dir.join("src/.env"), "match").unwrap();
    fs::write(dir.join("src/credentials.json"), "match").unwrap();
    fs::write(root.join("outside"), "match outside").unwrap();
    fs::hard_link(root.join("outside"), dir.join("src/hard")).unwrap();
    symlink(root.join("outside"), dir.join("src/link")).unwrap();
    symlink(&root, dir.join("alias")).unwrap();

    let checkout = Checkout::open(dir.clone(), identity(&dir).unwrap()).unwrap();
    let list = checkout.list_files(Some("src".into()), None).unwrap();
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.entries[0].path, "src/one.txt");
    let hits = checkout.search_files(None, "match", Some(1)).unwrap();
    assert!(hits.truncated);
    assert_eq!(hits.matches.len(), 1);
    assert_eq!(hits.matches[0].column, 3);
    let path = &hits.matches[0].path;
    let file = checkout.read_file(path).unwrap();

    for denied in [
        "/outside",
        "../outside",
        "src/../outside",
        "src/.env",
        "src/credentials.json",
        "src/link",
        "src/hard",
        "alias/outside",
    ] {
        assert!(checkout.read_file(denied).is_err());
        assert!(checkout.write_file(denied, &file.version, "no").is_err());
    }
    assert_eq!(
        fs::read_to_string(root.join("outside")).unwrap(),
        "match outside"
    );
    let saved = checkout.write_file(path, &file.version, "changed").unwrap();
    let state = checkout
        .watch_file(path.clone(), Some(file.version.clone()))
        .unwrap();
    assert!(state.exists && state.changed);
    assert_eq!(state.version.as_deref(), Some(saved.version.as_str()));
    assert!(matches!(
        checkout.write_file(path, &file.version, "stale"),
        Err(Error::FileChanged)
    ));
    assert_eq!(checkout.read_file(path).unwrap().text, "changed");

    fs::remove_file(dir.join(path)).unwrap();
    let removed = checkout
        .watch_file(path.clone(), Some(saved.version))
        .unwrap();
    assert!(!removed.exists && removed.changed);
}

#[test]
fn a_replaced_root_cannot_authorize_a_file_or_a_saved_review() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let dir = root.join("original");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("draft"), "before").unwrap();
    let key = identity(&dir).unwrap();
    let checkout = Checkout::open(dir.clone(), key).unwrap();
    let file = checkout.read_file("draft").unwrap();
    let mut patch = Patch {
        thread_id: "thread".into(),
        turn_id: "turn".into(),
        owner_id: "owner".into(),
        files: Vec::new(),
        preexisting: vec!["draft".into()],
        omitted: false,
        available: true,
    };
    assert!(safe_patch(Some(&checkout), &patch));

    fs::rename(&dir, root.join("moved")).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("draft"), "after").unwrap();
    assert!(matches!(
        Checkout::open(dir.clone(), key),
        Err(Error::CheckoutUnavailable)
    ));
    assert!(checkout.read_file("draft").is_err());
    assert!(
        checkout
            .write_file("draft", &file.version, "replacement")
            .is_err()
    );
    assert_eq!(fs::read_to_string(dir.join("draft")).unwrap(), "after");
    assert!(!safe_patch(Some(&checkout), &patch));
    assert!(safe_patch(None, &patch));
    patch.preexisting.push("config/.ssh/key".into());
    assert!(!safe_patch(None, &patch));
}
