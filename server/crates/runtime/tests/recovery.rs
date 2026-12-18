//! Recovery is restricted to the exclusive profile owner.
use lil_code_runtime::{Providers, open};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use uuid::Uuid;

fn folder(parent: &Path, name: &str) -> PathBuf {
    let child = parent.join(name);
    fs::DirBuilder::new().mode(0o700).create(&child).unwrap();
    child
}

fn home(root: &Path) -> PathBuf {
    folder(&folder(root, &Uuid::new_v4().to_string()), "home")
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
