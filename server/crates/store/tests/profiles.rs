//! Exercise the public profile and transaction contract on disposable data.

use miso_protocol::error::Kind;
use miso_store::kinds;
use miso_store::{Db, Lookup, ReceiptKey};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

const LOCAL: kinds::Local<String> = kinds::Local::new("local");
const PASSWORD: &str = "temporary profile fixture";

#[test]
fn a_brief_discovery_probe_does_not_prevent_owning_the_profile() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    let id = Db::open(&profile, PASSWORD).unwrap().id();
    let probe = fs::File::open(profile.join("server.lock")).unwrap();
    probe.try_lock().unwrap();
    // Simulate getting descheduled during the vacancy check. A live
    // server, in contrast, keeps this lock throughout the attempts.
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(4));
        probe.unlock().unwrap();
    });
    let opened = Db::open(&profile, PASSWORD);
    release.join().unwrap();
    assert_eq!(opened.unwrap().id(), id);
}

#[test]
fn a_profile_stays_private_encrypted_and_exclusive_across_restart() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("profile");
    let db = Db::open(&path, PASSWORD).unwrap();
    let identity = db.id();
    assert_eq!(db.profile(), path.canonicalize().unwrap());
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
    assert!(Db::open(&path, PASSWORD).is_err());

    let marker = "storage-fixture-private-value";
    db.save_binding(
        "sample",
        &miso_protocol::Binding {
            path: marker.into(),
            trusted: false,
        },
        (u64::MAX, 9),
    )
    .unwrap();
    for entry in fs::read_dir(&path).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(!bytes.windows(marker.len()).any(|s| s == marker.as_bytes()));
    }
    drop(db);

    let wrong = Db::open(&path, "different fixture password").err().unwrap();
    assert_eq!(wrong.to_string(), "Could not unlock profile");
    assert!(!format!("{wrong:#}").contains("different fixture password"));
    let db = Db::open(&path, PASSWORD).unwrap();
    assert_eq!(db.id(), identity);
    assert_eq!(
        db.binding("sample")
            .unwrap()
            .map(|(b, key)| {
                assert_eq!(key, (u64::MAX, 9));
                b.path
            })
            .as_deref(),
        Some(marker)
    );
}

#[test]
fn weak_passphrases_public_directories_and_symlinks_are_refused() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("profile");
    for password in ["short", "fixture with a\0byte"] {
        assert!(Db::open(&path, password).is_err());
    }
    assert!(!path.exists());
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Db::open(&path, PASSWORD).is_err());
    assert!(!path.join("server.lock").exists());

    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let alias = root.path().join("alias");
    symlink(&path, &alias).unwrap();
    assert!(Db::open(&alias, PASSWORD).is_err());
    let other = root.path().join("other");
    // A valid, unlocked database with the same password would open if
    // SQLite or the lock implementation followed either symlink.
    let original = Db::open(&other, PASSWORD).unwrap().id();
    for file in ["server.lock", "state.sqlite"] {
        let link = path.join(file);
        symlink(other.join(file), &link).unwrap();
        assert!(Db::open(&path, PASSWORD).is_err());
        fs::remove_file(link).unwrap();
    }
    assert_eq!(Db::open(&other, PASSWORD).unwrap().id(), original);
}

#[test]
fn changes_private_rows_and_client_receipts_commit_or_roll_back_together() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("profile");
    let db = Db::open(&path, PASSWORD).unwrap();
    let key = ReceiptKey {
        client: "client-a",
        request: "create".into(),
        fingerprint: blake3::hash(b"fixture input"),
    };
    let result = json!({"projectId":"p"});
    let save = || {
        db.put(kinds::PIN, "p", &true).unwrap();
        db.insert_once(LOCAL, "p", &"fixture".to_owned()).unwrap();
        key.insert(&db, &result).unwrap();
    };
    {
        let _transaction = db.transaction().unwrap();
        save();
        assert!(db.transaction().is_err());
        let error = db
            .insert_once(LOCAL, "p", &"private".to_owned())
            .unwrap_err();
        assert_eq!(error.kind, Kind::Internal);
        assert_eq!(error.code, "internal");
        assert_eq!(error.to_string(), "Server could not complete the operation");
    }
    assert_eq!(db.revision().unwrap(), 0);
    assert!(db.list(kinds::PIN).unwrap().is_empty());
    assert!(db.local(LOCAL, "p").unwrap().is_none());
    assert!(matches!(key.lookup::<Value>(&db).unwrap(), Lookup::Vacant));

    let tx = db.transaction().unwrap();
    save();
    tx.commit().unwrap();
    drop(db);

    let db = Db::open(&path, PASSWORD).unwrap();
    assert!(db.get(kinds::PIN, "p").unwrap());
    assert_eq!(db.revision().unwrap(), 1);
    assert_eq!(db.local(LOCAL, "p").unwrap().as_deref(), Some("fixture"));
    assert!(key.release_pending(&db).is_err());
    assert!(key.complete(&db, &json!({})).is_err());
    assert!(matches!(key.lookup::<Value>(&db).unwrap(), Lookup::Replay(saved) if saved == result));
    let conflict = ReceiptKey {
        request: key.request.clone(),
        fingerprint: blake3::hash(b"different input"),
        ..key
    };
    assert!(matches!(
        conflict.lookup::<Value>(&db).unwrap(),
        Lookup::Conflict
    ));
    assert!(!db.has_receipt("client-b", &key.request).unwrap());
}

#[test]
fn only_a_matching_pending_receipt_can_be_released_or_completed() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), PASSWORD).unwrap();
    let key = ReceiptKey {
        client: "client-a",
        request: "operation".into(),
        fingerprint: blake3::hash(b"input"),
    };
    let conflict = ReceiptKey {
        request: key.request.clone(),
        fingerprint: blake3::hash(b"different input"),
        ..key
    };
    key.insert(&db, &Value::Null).unwrap();
    assert!(conflict.release_pending(&db).is_err());
    assert!(conflict.complete(&db, &json!({})).is_err());
    key.release_pending(&db).unwrap();
    assert!(matches!(key.lookup::<Value>(&db).unwrap(), Lookup::Vacant));

    key.insert(&db, &Value::Null).unwrap();
    let result = json!({"created": true});
    key.complete(&db, &result).unwrap();
    assert!(matches!(key.lookup::<Value>(&db).unwrap(), Lookup::Replay(saved) if saved == result));
}
