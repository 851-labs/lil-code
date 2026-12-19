//! Simulate a hard exit using a private profile and a dummy login target.
use super::super::{LoginView, directory, probe_dir, recover_logins};
use crate::uid;
use std::{
    fs,
    os::unix::fs::symlink,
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

#[cfg(target_os = "linux")]
#[test]
fn recovery_only_removes_private_empty_mount_points() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().canonicalize().unwrap();
    let workers = folder(&profile, "native-workers");
    let create = |mode, bytes: &[u8]| {
        let target = folder(&home(&workers), ".codex").join("auth.json");
        fs::write(&target, bytes).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(mode)).unwrap();
        target
    };
    let mount = create(0o444, b"");
    let private_mount = create(0o400, b"");
    let writable = create(0o600, b"");
    let occupied = create(0o444, b"unrelated");
    let shared = create(0o444, b"");
    fs::hard_link(&shared, profile.join("other")).unwrap();
    recover_logins(&profile).unwrap();
    assert!(!mount.exists() && !private_mount.exists());
    assert!(writable.exists() && shared.exists());
    assert_eq!(fs::read(occupied).unwrap(), b"unrelated");
}
