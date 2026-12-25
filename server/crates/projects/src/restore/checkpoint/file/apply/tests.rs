//! Interleave real editor saves at the boundaries of the same operations
//! used by Target::apply. No timing or process-wide filesystem settings.
use super::{Entry, File, MAX_FILE, Pending, Target, identity, write_stage};
use std::{fs, os::unix::fs::symlink, path::PathBuf};
use tempfile::{TempDir, tempdir};

const FILE: &str = "src/draft";
const BEFORE: &str = "before the turn";
const AFTER: &str = "reviewed turn";

struct Fixture {
    root: TempDir,
    target: Target,
    entry: Entry,
    restored: &'static str,
}

impl Fixture {
    fn new(before: Option<&'static str>, after: Option<&str>) -> Self {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        let path = root.path().join(FILE);
        let target = Target::open(root.path(), FILE).unwrap();
        if let Some(text) = before {
            fs::write(&path, text).unwrap();
        }
        let old = target.read(MAX_FILE).unwrap().mark;
        match after {
            Some(text) => fs::write(&path, text).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
        let entry = Entry {
            parent: identity(&target.dir).unwrap(),
            before: old,
            after: target.read(MAX_FILE).unwrap().mark,
        };
        Self {
            root,
            target,
            entry,
            restored: before.unwrap_or_default(),
        }
    }

    fn prepare(&self) -> Pending<'_> {
        self.target
            .prepare(self.root.path(), FILE, &self.entry, self.restored)
            .unwrap()
    }

    fn path(&self) -> PathBuf {
        self.root.path().join(FILE)
    }

    fn save(&self, text: &str) {
        let next = self.root.path().join("editor");
        fs::write(&next, text).unwrap();
        fs::rename(next, self.path()).unwrap();
    }

    fn backups(&self) -> Vec<String> {
        fs::read_dir(self.root.path().join("src"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p != &self.path())
            .map(|p| fs::read_to_string(p).unwrap())
            .collect()
    }
}

fn operations() -> [Fixture; 3] {
    [
        Fixture::new(Some(BEFORE), Some(AFTER)),
        Fixture::new(None, Some(AFTER)),
        Fixture::new(Some(BEFORE), None),
    ]
}

#[test]
fn earlier_save_invalidates_all_three_actions() {
    for f in operations() {
        f.save("editor");
        let target = Target::open(f.root.path(), FILE).unwrap();
        let error = target
            .apply(f.root.path(), FILE, &f.entry, f.restored)
            .unwrap_err();
        assert_eq!(error.code(), "stale_state");
        assert_eq!(fs::read_to_string(f.path()).unwrap(), "editor");
        assert!(f.backups().is_empty());
    }
}

#[test]
fn save_between_validation_and_rename_is_recovered() {
    for f in operations() {
        let pending = f.prepare();
        f.save("editor");
        assert_eq!(pending.commit().unwrap_err().code(), "stale_state");
        assert_eq!(fs::read_to_string(f.path()).unwrap(), "editor");
        assert!(f.backups().is_empty());
    }
}

#[test]
fn newer_save_after_rename_wins_and_any_displaced_file_is_retained() {
    for f in operations() {
        let pending = f.prepare().publish().unwrap();
        f.save("newest");
        let error = pending.finish().unwrap_err();
        assert_eq!(fs::read_to_string(f.path()).unwrap(), "newest");
        if f.entry.after.is_some() {
            assert_eq!(error.code(), "restore_conflict");
            assert_eq!(f.backups(), [AFTER]);
        } else {
            assert_eq!(error.code(), "stale_state");
            assert!(f.backups().is_empty());
        }
    }
}

#[test]
fn rollback_preserves_a_second_save_at_the_live_path() {
    let f = Fixture::new(Some(BEFORE), Some(AFTER));
    let pending = f.prepare();
    f.save("first");
    let pending = pending.publish().unwrap();
    // The displaced file was stale. An editor saves again just before rollback.
    f.save("second");
    assert_eq!(pending.rollback().unwrap_err().code(), "restore_conflict");
    assert_eq!(fs::read_to_string(f.path()).unwrap(), "second");
    assert_eq!(f.backups(), ["first"]);
}

#[test]
fn parent_redirect_rolls_back_in_the_held_directory_only() {
    for f in operations() {
        let pending = f.prepare();
        let old = f.root.path().join("old");
        let redirect = f.root.path().join("src");
        fs::rename(&redirect, &old).unwrap();
        let outside = f.root.path().join("draft");
        fs::write(&outside, "outside").unwrap();
        symlink(f.root.path(), &redirect).unwrap();
        assert_eq!(pending.commit().unwrap_err().code(), "stale_state");
        assert_eq!(fs::read_to_string(outside).unwrap(), "outside");
        if f.entry.after.is_some() {
            assert_eq!(fs::read_to_string(old.join("draft")).unwrap(), AFTER);
        }
        assert_eq!(
            fs::read_dir(old).unwrap().count(),
            usize::from(f.entry.after.is_some())
        );
    }
}

#[test]
fn swapped_in_links_are_never_followed() {
    for hardlink in [false, true] {
        let f = Fixture::new(Some(BEFORE), Some(AFTER));
        let outside = f.root.path().join("outside");
        fs::write(&outside, "external").unwrap();
        let pending = f.prepare();
        fs::remove_file(f.path()).unwrap();
        if hardlink {
            fs::hard_link(&outside, f.path()).unwrap();
        } else {
            symlink(&outside, f.path()).unwrap();
        }
        assert_eq!(pending.commit().unwrap_err().code(), "stale_state");
        if !hardlink {
            assert_eq!(fs::read_link(f.path()).unwrap(), outside);
        }
        assert_eq!(fs::read_to_string(f.path()).unwrap(), "external");
        assert_eq!(fs::read_to_string(outside).unwrap(), "external");
        assert!(f.backups().is_empty());
    }
}

#[test]
fn never_install_a_substituted_stage() {
    let f = Fixture::new(Some(BEFORE), Some(AFTER));
    let pending = f.prepare();
    let temp = f.root.path().join("src").join(&pending.temp);
    fs::remove_file(&temp).unwrap();
    let outside = f.root.path().join("outside");
    fs::write(&outside, "external").unwrap();
    symlink(&outside, &temp).unwrap();
    assert_eq!(pending.commit().unwrap_err().code(), "restore_conflict");
    assert_eq!(fs::read_to_string(f.path()).unwrap(), AFTER);
    assert_eq!(fs::read_link(temp).unwrap(), outside);
    assert_eq!(fs::read_to_string(outside).unwrap(), "external");
}

#[test]
fn failed_write_cleans_only_unmodified_staging_bytes() {
    use std::io::{Seek, SeekFrom};
    for (prefix, takeover) in [("", false), ("before", false), ("before", true)] {
        let f = Fixture::new(Some(BEFORE), Some(AFTER));
        let temp = ".miso-restore-write";
        let path = f.root.path().join("src").join(temp);
        fs::write(&path, prefix).unwrap();
        // Start at the end of a partial write. Read-only forces a real
        // write failure even as root. The takeover keeps the same length.
        let mut file = File::open(&path).unwrap();
        file.seek(SeekFrom::End(0)).unwrap();
        if takeover {
            fs::write(&path, "editor").unwrap();
        }
        let error = write_stage(
            file,
            &f.target.dir,
            temp,
            f.entry.before.as_ref().unwrap(),
            BEFORE,
        )
        .err()
        .unwrap();
        assert_eq!(fs::read_to_string(f.path()).unwrap(), AFTER);
        if takeover {
            assert_eq!(fs::read_to_string(path).unwrap(), "editor");
            assert_eq!(error.code(), "restore_conflict");
        } else {
            assert!(!path.exists());
            assert_eq!(error.code(), "restore_unavailable");
        }
    }
}

#[test]
fn saving_through_a_still_open_editor_handle_recovers_the_new_bytes() {
    for f in [
        Fixture::new(Some(BEFORE), Some(AFTER)),
        Fixture::new(None, Some(AFTER)),
    ] {
        use std::io::Write;
        let mut editor = fs::OpenOptions::new().write(true).open(f.path()).unwrap();
        let pending = f.prepare().publish().unwrap();
        editor.set_len(0).unwrap();
        editor.write_all(b"editor save").unwrap();
        assert_eq!(pending.finish().unwrap_err().code(), "stale_state");
        assert_eq!(fs::read_to_string(f.path()).unwrap(), "editor save");
        assert!(f.backups().is_empty());
    }
}

#[test]
fn a_foreign_backup_must_not_be_used_for_rollback() {
    let f = Fixture::new(Some(BEFORE), Some(AFTER));
    let pending = f.prepare().publish().unwrap();
    let backup = f.root.path().join("src").join(&pending.temp);
    let saved = f.root.path().join("saved");
    fs::rename(&backup, &saved).unwrap();
    let outside = f.root.path().join("external");
    fs::write(&outside, "outside").unwrap();
    symlink(&outside, &backup).unwrap();
    let err = pending.finish().unwrap_err();
    assert_eq!(fs::read_to_string(f.path()).unwrap(), BEFORE);
    assert_eq!(fs::read_to_string(saved).unwrap(), AFTER);
    assert_eq!(fs::read_link(backup).unwrap(), outside);
    assert_eq!(fs::read_to_string(outside).unwrap(), "outside");
    assert_eq!(err.code(), "restore_conflict");
}

#[test]
fn a_substitute_before_the_first_backup_check_cannot_authorize_itself() {
    for before in [Some(BEFORE), None] {
        let f = Fixture::new(before, Some(AFTER));
        let moved = f.prepare().exchange().unwrap();
        let backup = f.root.path().join("src").join(&moved.temp);
        let saved = f.root.path().join("saved");
        fs::rename(&backup, &saved).unwrap();
        fs::write(&backup, "another file").unwrap();
        assert_eq!(moved.check_backup().unwrap_err().code(), "restore_conflict");
        assert_eq!(moved.rollback().unwrap_err().code(), "restore_conflict");
        assert_eq!(fs::read_to_string(saved).unwrap(), AFTER);
        assert_eq!(fs::read_to_string(backup).unwrap(), "another file");
        if let Some(expected) = before {
            assert_eq!(fs::read_to_string(f.path()).unwrap(), expected);
        } else {
            assert!(!f.path().exists());
        }
    }
}
