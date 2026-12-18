//! Check Linux launch arguments on both hosts and exercise Bubblewrap on Linux.
use super::{Paths, bubblewrap, command};
use crate::{Checkout, ClaudeLogin, Launch, Network};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tokio::process::Command;

const EDIT: Launch = Launch::OpenCode {
    checkout: Checkout::Edit,
    network: Network::Offline,
};
const CODEX: Launch = Launch::Codex {
    checkout: Checkout::ReadOnly,
    network: Network::Offline,
};

fn fixture(executable: &str) -> (tempfile::TempDir, Paths) {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("project path");
    let home = root.path().join("account home");
    fs::create_dir(&cwd).unwrap();
    fs::create_dir(&home).unwrap();
    (
        root,
        Paths {
            executable: executable.into(),
            cwd,
            home,
        },
    )
}

#[test]
fn launcher_requires_bubblewrap_at_a_known_system_path() {
    let (_root, paths) = fixture("/bin/sh");
    let result = command(&paths, Launch::Mcp);
    if let Some(program) = ["/usr/bin/bwrap", "/bin/bwrap"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
    {
        assert_eq!(result.unwrap().as_std().get_program(), program);
    } else {
        assert!(result.is_err());
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn offline_project_tools_can_compile_with_the_system_cc() {
    use std::os::unix::fs::PermissionsExt;

    if !Path::new("/usr/bin/cc").is_file()
        || !Path::new("/usr/include/stdio.h").is_file()
        || !Path::new("/usr/bin/bwrap").is_file()
    {
        eprintln!("Skipping the compiler check. Install cc, libc headers and Bubblewrap.");
        return;
    }
    let (root, fixture) = fixture("/bin/sh");
    fs::set_permissions(&fixture.home, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(root.path().join("private"), "outside the project").unwrap();
    fs::write(
        fixture.cwd.join("check.c"),
        "#include <limits.h>\n#include <stdio.h>\nint main(void) { puts(\"ok\"); return INT_MIN >= 0; }\n",
    )
    .unwrap();
    for compiler in ["/usr/bin/cc", "/usr/bin/c++"] {
        if !Path::new(compiler).is_file() {
            continue;
        }
        let mut cmd = crate::command(
            &fixture.executable,
            Launch::Mcp,
            &fixture.cwd,
            &fixture.home,
        )
        .unwrap();
        let result = cmd
            .args([
                "-ec",
                r#"
                    test ! -e ../private
                    test ! -e /etc/passwd
                    test ! -e /etc/alternatives/editor
                    test ! -w check.c
                    "$1" -Werror check.c -o "$TMPDIR/check"
                    exec "$TMPDIR/check"
                "#,
                "compile",
                compiler,
            ])
            .output()
            .await
            .unwrap();
        assert!(
            result.status.success(),
            "{compiler} failed. {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"ok\n");
    }
}

#[test]
fn linux_mounts_git_metadata_read_only_after_checkout() {
    let (_root, s) = fixture("/bin/sh");
    let root = s.cwd.join(".git");
    let nested = s.cwd.join("sub/.git");
    fs::create_dir(&root).unwrap();
    fs::create_dir(s.cwd.join("sub")).unwrap();
    fs::write(&nested, "gitdir: ../.git/modules/sub").unwrap();
    let mut cmd = Command::new("/usr/bin/bwrap");
    bubblewrap(&mut cmd, &s, EDIT).unwrap();
    let args: Vec<_> = cmd.as_std().get_args().collect();
    let writable = args
        .windows(3)
        .position(|a| a[0] == "--bind" && a[1] == s.cwd)
        .unwrap();
    for path in [root, nested] {
        assert!(
            args[writable + 3..]
                .windows(3)
                .any(|a| a[0] == "--ro-bind" && a[1] == path && a[2] == path)
        );
    }
}

#[test]
fn refuses_aliased_nested_metadata_before_enabling_edits() {
    let (_root, s) = fixture("/bin/sh");
    let nested = s.cwd.join("sub/.GiT");
    fs::create_dir(s.cwd.join("sub")).unwrap();
    let pointer = s.home.join("outside");
    fs::write(&pointer, "synthetic worktree pointer").unwrap();
    for hard_link in [false, true] {
        if hard_link {
            fs::hard_link(&pointer, &nested).unwrap();
        } else {
            std::os::unix::fs::symlink(&pointer, &nested).unwrap();
        }
        let mut cmd = Command::new("/usr/bin/bwrap");
        assert!(bubblewrap(&mut cmd, &s, EDIT).is_err());
        fs::remove_file(&nested).unwrap();
    }
}

#[test]
fn linux_plan_keeps_host_network_and_writes_opt_in() {
    let (_root, s) = fixture("/opt/agent/bin/tool");
    let exe = s.executable.as_path();
    for checkout in [Checkout::ReadOnly, Checkout::Edit] {
        for network in [Network::Offline, Network::Enabled] {
            let mut cmd = Command::new("/usr/bin/bwrap");
            bubblewrap(&mut cmd, &s, Launch::OpenCode { checkout, network }).unwrap();
            let args: Vec<_> = cmd.as_std().get_args().collect();
            assert!(args.iter().any(|a| *a == "--unshare-all"));
            assert!(args.iter().any(|a| *a == "--disable-userns"));
            assert_eq!(
                args.iter().any(|a| *a == "--share-net"),
                network == Network::Enabled
            );
            assert!(
                args.windows(3)
                    .any(|a| a[0] == "--ro-bind" && a[1] == exe && a[2] == exe)
            );
            assert!(args.windows(3).any(|a| a[0]
                == if checkout == Checkout::Edit {
                    "--bind"
                } else {
                    "--ro-bind"
                }
                && a[1] == s.cwd
                && a[2] == s.cwd));
            for parent in ["/tmp", "/"] {
                assert!(
                    args.windows(2)
                        .any(|a| a[0] == "--remount-ro" && a[1] == parent)
                );
            }
            // The host root is never a bind source or destination.
            assert_eq!(args.iter().filter(|a| **a == "/").count(), 1);
        }
    }
}

#[test]
fn linux_launcher_never_mounts_host_login_state() {
    let (_root, s) = fixture("/opt/agent/bin/claude");
    let exe = s.executable.as_path();
    let mut cmd = Command::new("/usr/bin/bwrap");
    bubblewrap(&mut cmd, &s, Launch::Claude(ClaudeLogin::Offline)).unwrap();
    let args: Vec<_> = cmd.as_std().get_args().collect();
    let sources: Vec<_> = args
        .windows(2)
        .filter(|a| a[0] == "--bind" || a[0] == "--ro-bind")
        .map(|a| Path::new(a[1]))
        .collect();
    assert_eq!(sources, [exe, &s.home, &s.cwd]);
    assert!(!args.iter().any(|a| a.to_string_lossy().contains(".claude")));
}

#[test]
fn codex_runtime_is_private_and_cannot_be_shadowed_by_a_bind() {
    let (_root, s) = fixture("/bin/sh");
    let reserved = PathBuf::from(format!("/tmp/codex-daemon-{}", rustix::process::geteuid()));
    let mut cmd = Command::new("/usr/bin/bwrap");
    bubblewrap(&mut cmd, &s, CODEX).unwrap();
    let args: Vec<_> = cmd.as_std().get_args().collect();
    assert!(
        args.windows(4)
            .any(|a| a[0] == "--perms" && a[1] == "0700" && a[2] == "--dir" && a[3] == reserved)
    );
    assert!(!args.iter().any(|a| *a == "--disable-userns"));
    for path in [
        Path::new("/tmp"),
        reserved.as_path(),
        &reserved.join("child"),
    ] {
        let mut cmd = Command::new("/usr/bin/bwrap");
        let mut blocked = Paths {
            executable: s.executable.clone(),
            home: s.home.clone(),
            cwd: path.to_owned(),
        };
        assert!(bubblewrap(&mut cmd, &blocked, CODEX).is_err());
        std::mem::swap(&mut blocked.cwd, &mut blocked.home);
        assert!(bubblewrap(&mut cmd, &blocked, CODEX).is_err());
        std::mem::swap(&mut blocked.home, &mut blocked.executable);
        assert!(bubblewrap(&mut cmd, &blocked, CODEX).is_err());
    }
}

#[test]
fn only_codex_allows_nested_namespaces() {
    let (_root, paths) = fixture("/bin/sh");
    for launch in [
        Launch::Inspect,
        Launch::Mcp,
        Launch::Claude(ClaudeLogin::Offline),
        EDIT,
        CODEX,
    ] {
        let mut cmd = Command::new("/usr/bin/bwrap");
        bubblewrap(&mut cmd, &paths, launch).unwrap();
        let args: Vec<_> = cmd.as_std().get_args().collect();
        assert_eq!(
            args.iter().any(|a| *a == "--disable-userns"),
            launch != CODEX
        );
        assert_eq!(
            args.iter()
                .any(|a| a.to_string_lossy().starts_with("/tmp/codex-daemon-")),
            launch == CODEX
        );
        assert!(!args.iter().any(|a| *a == "--share-net"));
        assert!(!args.iter().any(|a| *a == "/etc/alternatives"));
        if matches!(launch, Launch::Inspect | Launch::Claude(_)) {
            assert!(
                !args
                    .iter()
                    .any(|a| *a == "--symlink" || *a == "/usr/include")
            );
        }
        assert!(args.windows(3).any(|a| a[0]
            == if launch == EDIT {
                "--bind"
            } else {
                "--ro-bind"
            }
            && a[1] == paths.cwd
            && a[2] == paths.cwd));
    }
}
