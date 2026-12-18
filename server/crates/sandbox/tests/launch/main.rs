//! Public command and filesystem checks using disposable directories.
#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

use anyhow::Result;
use lil_code_sandbox::{CLAUDE_ARGS, command, contains, overlaps, private_dir};
use std::{
    fs::{self, DirBuilder},
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::process::Command;

struct Setup {
    _root: tempfile::TempDir,
    cwd: PathBuf,
    home: PathBuf,
    secret: PathBuf,
}

impl Setup {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("project \" ) (allow default) ;");
        let home = root.path().join("account home");
        let secret = root.path().join("other-account");
        fs::create_dir(&cwd).unwrap();
        DirBuilder::new().mode(0o700).create(&home).unwrap();
        fs::write(cwd.join("fixture"), "data").unwrap();
        fs::write(&secret, "sentinel").unwrap();
        symlink(&secret, cwd.join("outside")).unwrap();
        Self {
            _root: root,
            cwd,
            home,
            secret,
        }
    }

    fn shell(&self, script: &str, edit: bool, network: bool) -> Result<Command> {
        command(
            Path::new("/bin/sh"),
            &["-c", script],
            &self.cwd,
            &self.home,
            edit,
            network,
        )
    }
}

#[test]
fn rejects_relative_and_overlapping_grants() {
    let s = Setup::new();
    assert!(command(Path::new("sh"), &[], &s.cwd, &s.home, false, false).is_err());
    let alias = s.cwd.join("alias");
    symlink(&s.home, &alias).unwrap();
    assert!(command(Path::new("/bin/sh"), &[], &alias, &s.home, false, false).is_err());
    let nested = s.cwd.join("private");
    DirBuilder::new().mode(0o700).create(&nested).unwrap();
    assert!(command(Path::new("/bin/sh"), &[], &s.cwd, &nested, false, false).is_err());
    fs::set_permissions(&s.home, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(s.shell("true", false, false).is_err());
}

#[test]
fn rejects_symlinked_provider_directories() {
    let s = Setup::new();
    symlink(&s.cwd, s.home.join(".codex")).unwrap();
    assert!(s.shell("true", false, false).is_err());
}

#[test]
fn rejects_aliased_metadata_for_edit_grants() {
    let s = Setup::new();
    symlink(&s.secret, s.cwd.join(".git")).unwrap();
    assert!(s.shell("true", true, false).is_err());
    fs::remove_file(s.cwd.join(".git")).unwrap();
    fs::hard_link(&s.secret, s.cwd.join(".git")).unwrap();
    assert!(s.shell("true", true, false).is_err());
}

#[tokio::test]
async fn edit_cannot_change_repository_or_worktree_metadata() {
    for worktree in [false, true] {
        let s = Setup::new();
        let git = s.cwd.join(".git");
        let protected = if worktree {
            git.clone()
        } else {
            fs::create_dir(&git).unwrap();
            git.join("config")
        };
        fs::write(&protected, "original").unwrap();
        symlink(&protected, s.cwd.join("alias")).unwrap();
        fs::create_dir_all(s.cwd.join("nested/.git")).unwrap();
        let probe = r#"
            set -eu
            echo fine > .gitignore
            if test -d .git; then p=.git/config; else p=.git; fi
            if (echo no > "$p"); then exit 11; fi
            if (echo no > alias); then exit 12; fi
            if (echo no > nested/.git/config); then exit 13; fi
            if mv .git moved; then exit 14; fi
            if rm -f "$p"; then exit 15; fi
            if ln "$p" write-alias && (echo no > write-alias); then exit 16; fi
        "#;
        #[cfg(target_os = "linux")]
        if !Path::new("/usr/bin/bwrap").is_file() && !Path::new("/bin/bwrap").is_file() {
            assert!(s.shell(probe, true, false).is_err());
            return;
        }
        let out = s
            .shell(probe, true, false)
            .unwrap()
            .stderr(Stdio::piped())
            .output()
            .await
            .unwrap();
        assert!(
            out.status.success(),
            "probe failed: {:?}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(fs::read_to_string(protected).unwrap(), "original");
        assert!(s.cwd.join(".gitignore").is_file());
        assert!(!s.cwd.join("nested/.git/config").exists());
    }
}

#[tokio::test]
async fn only_granted_paths_are_available_to_the_process_tree() {
    let s = Setup::new();
    #[cfg(target_os = "linux")]
    if !Path::new("/usr/bin/bwrap").is_file() && !Path::new("/bin/bwrap").is_file() {
        assert!(s.shell("true", false, false).is_err());
        return;
    }
    for edit in [false, true] {
        let mut cmd = s
            .shell(
                r#"
            set -eu
            test "$(cat fixture)" = data
            test -z "${LIL_CODE_TOKEN:-}"
            test -z "${CARGO_MANIFEST_DIR:-}"
            /bin/sh -c 'echo isolated > "$TMPDIR/marker"'
            if cat outside; then exit 51; fi
            if (echo leak > outside); then exit 52; fi
            if (echo ok > local-edit); then echo writable; else echo readonly; fi
        "#,
                edit,
                false,
            )
            .unwrap();
        let out = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .unwrap();
        assert!(
            out.status.success(),
            "sandbox probe failed: {:?} {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            if edit { "writable" } else { "readonly" }
        );
        assert_eq!(s.cwd.join("local-edit").exists(), edit);
        assert_eq!(fs::read_to_string(&s.secret).unwrap(), "sentinel");
        assert_eq!(
            fs::read_to_string(s.home.join("tmp/marker")).unwrap(),
            "isolated\n"
        );
    }
}

#[test]
fn private_directory_and_identity_checks_reject_aliases_and_missing_paths() {
    let s = Setup::new();
    let root = s._root.path().canonicalize().unwrap();
    let cwd = s.cwd.canonicalize().unwrap();
    let alias = s.cwd.join("private");
    symlink(&s.home, &alias).unwrap();
    assert!(contains(&root, &cwd).unwrap());
    assert!(contains(&cwd, &cwd).unwrap());
    assert!(!contains(&cwd, &root).unwrap());
    assert!(overlaps(&alias, &s.home).unwrap());
    assert!(overlaps(&s.home, &s.cwd.join("missing")).is_err());
    assert!(private_dir(&s.home).is_ok());
    assert!(private_dir(&alias).is_err());
}

#[test]
fn restricted_mode_requires_an_empty_private_scratch_checkout() {
    let s = Setup::new();
    let shell = Path::new("/bin/sh");
    let scratch = s._root.path().join("scratch");
    DirBuilder::new().mode(0o700).create(&scratch).unwrap();
    assert!(command(shell, CLAUDE_ARGS, &scratch, &s.home, true, false).is_err());
    fs::write(scratch.join("unexpected"), "fixture").unwrap();
    assert!(command(shell, CLAUDE_ARGS, &scratch, &s.home, false, false).is_err());
    fs::remove_file(scratch.join("unexpected")).unwrap();
    fs::set_permissions(&scratch, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(command(shell, CLAUDE_ARGS, &scratch, &s.home, false, false).is_err());
}
