//! Simulate a hard exit using a private profile and a dummy login target.
use super::super::{LoginView, directory, probe_dir, recover_logins};
use crate::{Providers, open, uid};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

fn folder(parent: &Path, name: &str) -> PathBuf {
    let child = parent.join(name);
    directory(&child).unwrap();
    child
}

fn home(root: &Path) -> PathBuf {
    folder(&folder(root, &uid()), "home")
}

#[test]
fn a_probe_is_temporary_and_its_login_link_is_recoverable_after_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().canonicalize().unwrap();
    let first = probe_dir(&profile).unwrap();
    let second = probe_dir(&profile).unwrap();
    let link = |probe: &tempfile::TempDir| {
        let settings = folder(&probe.path().join("home"), ".codex");
        let link = settings.join("auth.json");
        symlink("stand-in", &link).unwrap();
        link
    };
    let normal = link(&first);
    let interrupted = link(&second);
    drop(first);
    assert!(!normal.is_symlink() && interrupted.is_symlink());
    let abandoned = second.keep();
    recover_logins(&profile).unwrap();
    assert!(!interrupted.is_symlink() && abandoned.is_dir());
}

#[tokio::test]
async fn reopening_removes_abandoned_login_links_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let profile = folder(&root, "profile");
    let workers = folder(&profile, "native-workers");
    let original = root.join("login-stand-in");
    fs::write(&original, "unchanged").unwrap();
    let link = folder(&home(&workers), ".codex").join("auth.json");
    symlink(&original, &link).unwrap();
    let broken = folder(&home(&workers), ".codex").join("auth.json");
    symlink(root.join("missing"), &broken).unwrap();

    let ordinary = folder(&home(&workers), ".codex").join("auth.json");
    fs::write(&ordinary, "private data").unwrap();
    let other = folder(&folder(&folder(&workers, "other"), "home"), ".codex").join("auth.json");
    symlink(&original, &other).unwrap();
    let outside = folder(&root, "outside");
    let protected = outside.join("auth.json");
    symlink(&original, &protected).unwrap();
    symlink(&outside, home(&workers).join(".codex")).unwrap();
    let untrusted = folder(&home(&workers), ".codex");
    symlink(&original, untrusted.join("auth.json")).unwrap();
    fs::set_permissions(&untrusted, fs::Permissions::from_mode(0o755)).unwrap();

    let passphrase = "disposable restart test";
    let (runtime, _, control) = open(&profile, passphrase, Providers::default(), None, false)
        .await
        .unwrap();
    assert!(!link.is_symlink() && !broken.is_symlink());
    assert!(other.is_symlink() && protected.is_symlink());
    assert!(untrusted.join("auth.json").is_symlink());
    assert_eq!(fs::read_to_string(&ordinary).unwrap(), "private data");
    assert_eq!(fs::read_to_string(&original).unwrap(), "unchanged");

    // A concurrent open must fail on the profile lock before removing any link.
    symlink(&original, &link).unwrap();
    assert!(
        open(&profile, passphrase, Providers::default(), None, false)
            .await
            .is_err()
    );
    assert!(link.is_symlink());
    control.shutdown().await;
    drop(runtime);
}

#[test]
fn login_guard_never_follows_a_replaced_settings_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = home(&root);
    let settings = folder(&home, ".codex");
    let outside = folder(&root, "outside");
    let protected = outside.join("auth.json");
    symlink("stand-in", &protected).unwrap();
    let guard = LoginView::for_home(&home).unwrap();
    symlink("stand-in", settings.join("auth.json")).unwrap();
    let moved = root.join("moved");
    fs::rename(&settings, &moved).unwrap();
    symlink(&outside, &settings).unwrap();
    drop(guard);
    assert!(!moved.join("auth.json").is_symlink());
    assert!(protected.is_symlink());
}
