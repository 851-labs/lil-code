//! No server, profile or Git repository is needed for the file API.
use lil_code_projects::{Checkout, Error, identity, safe_patch};
use lil_code_protocol::Patch;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

#[test]
fn command_copy_preserves_only_safe_inputs_and_executable_text() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let src = root.join("project");
    let copy = root.join("snapshot");
    let package = src.join("node_modules/sample");
    fs::create_dir_all(&package).unwrap();
    fs::create_dir_all(src.join(".git")).unwrap();
    fs::create_dir_all(src.join("target")).unwrap();
    let image = b"\x89PNG\r\n\x1a\n\0";
    fs::write(src.join("logo.png"), image).unwrap();
    fs::write(src.join("run"), "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(src.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(src.join("data.png"), b"\x01\0").unwrap();
    fs::write(src.join("binary"), b"\x7fELF\0").unwrap();
    fs::write(src.join("large.txt"), vec![b'x'; 270_000]).unwrap();
    fs::write(src.join(".env"), "private").unwrap();
    fs::write(package.join("package.json"), "{}").unwrap();
    fs::write(package.join("index.js"), vec![b'x'; 270_000]).unwrap();
    fs::write(package.join("addon.node"), "not a module").unwrap();
    fs::write(package.join("credentials.json"), "private").unwrap();
    fs::write(package.join(".npmrc"), "private").unwrap();
    fs::write(root.join("private"), "private").unwrap();
    fs::hard_link(root.join("private"), package.join("hard.js")).unwrap();
    symlink(root.join("private"), package.join("soft.js")).unwrap();
    symlink(&root, package.join("link")).unwrap();

    let checkout = Checkout::open(src.clone(), identity(&src).unwrap()).unwrap();
    let report = checkout.copy_command_sources(&copy).unwrap();
    assert_eq!(report.files, 4);
    assert_eq!(report.dependency_files, 2);
    assert_eq!(fs::read(copy.join("logo.png")).unwrap(), image);
    assert_eq!(
        copy.join("run").metadata().unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        copy.join("logo.png")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(checkout.read_file("logo.png").is_err());
    assert!(checkout.read_file("node_modules/sample/index.js").is_err());
    assert_eq!(
        copy.join("node_modules/sample/index.js")
            .metadata()
            .unwrap()
            .len(),
        270_000
    );
    for name in ["data.png", "binary", "large.txt", "target", ".env", ".git"] {
        assert!(!copy.join(name).try_exists().unwrap(), "{name}");
    }
    for name in [
        "addon.node",
        "credentials.json",
        ".npmrc",
        "hard.js",
        "soft.js",
        "link",
    ] {
        assert!(
            copy.join("node_modules/sample")
                .join(name)
                .symlink_metadata()
                .is_err(),
            "{name}"
        );
    }
    fs::write(copy.join("run"), "scratch").unwrap();
    assert!(checkout.copy_command_sources(&copy).is_err());
    assert_eq!(fs::read_to_string(copy.join("run")).unwrap(), "scratch");
    assert_ne!(fs::read_to_string(src.join("run")).unwrap(), "scratch");
}

#[test]
fn a_dependency_tree_over_budget_is_excluded_as_a_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let src = root.join("project");
    let modules = src.join("node_modules");
    fs::create_dir_all(&modules).unwrap();
    fs::write(src.join("source.js"), "test").unwrap();
    fs::write(
        modules.join("first.js"),
        "included only with the whole tree",
    )
    .unwrap();
    for n in 0..8 {
        let input = fs::File::create(modules.join(format!("{n}.js"))).unwrap();
        input.set_len(2 * 1024 * 1024).unwrap();
    }
    let checkout = Checkout::open(src.clone(), identity(&src).unwrap()).unwrap();
    let copy = root.join("snapshot");
    let report = checkout.copy_command_sources(&copy).unwrap();
    assert_eq!(
        (
            report.files,
            report.dependency_files,
            report.omitted_entries
        ),
        (1, 0, 1)
    );
    assert!(!copy.join("node_modules").exists());
    assert_eq!(fs::read_to_string(copy.join("source.js")).unwrap(), "test");
}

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
