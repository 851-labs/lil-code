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
    let active = LoginView::for_home(&first.path().join("home")).unwrap();
    let normal = link(&first);
    assert!(LoginView::for_home(&first.path().join("home")).is_err());
    assert!(normal.is_symlink());
    let interrupted = link(&second);
    let abandoned = second.keep();
    recover_logins(&profile).unwrap();
    assert!(normal.is_symlink() && !interrupted.is_symlink() && abandoned.is_dir());
    drop(active);
    assert!(!normal.is_symlink());
    drop(first);
    assert!(!normal.parent().unwrap().exists());
}

#[tokio::test]
async fn cancelled_blocking_setup_keeps_its_home_exclusive_until_cleanup() {
    use rustix::io::Errno;
    use std::{sync::mpsc, time::Duration};
    use tokio::sync::oneshot;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let first = home(&root);
    let pending = first.clone();
    let (ready, started) = oneshot::channel();
    let (release, wait) = mpsc::channel();
    let setup = tokio::task::spawn_blocking(move || {
        let guard = LoginView::for_home(&pending).unwrap();
        ready.send(()).unwrap();
        // Bound the test even if a regression makes the competing lock block.
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(guard);
    });
    started.await.unwrap();
    setup.abort();
    let busy = LoginView::for_home(&first).err().unwrap();
    assert_eq!(busy.downcast::<Errno>().unwrap(), Errno::WOULDBLOCK);
    let _other = LoginView::for_home(&home(&root)).unwrap();
    release.send(()).unwrap();
    setup.await.unwrap();
    let _next = LoginView::for_home(&first).unwrap();
    assert_eq!(fs::read_dir(first.join(".codex")).unwrap().count(), 0);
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
