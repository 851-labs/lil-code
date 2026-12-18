use super::*;

#[tokio::test]
async fn nested_codex_sandbox_preserves_outer_mount_permissions() {
    if !Path::new("/usr/bin/bwrap").is_file() && !Path::new("/bin/bwrap").is_file() {
        return;
    }
    let s = Setup::new();
    fs::create_dir(s.cwd.join(".git")).unwrap();
    fs::write(s.cwd.join(".git/config"), "original").unwrap();
    fs::write(
        s.cwd.join("app-server"),
        r#"
            set -eu
            runtime="/tmp/codex-daemon-$(id -u)"
            test "$(stat -c %a "$runtime")" = 700
            test -z "$(ls -A "$runtime")"
            bwrap --unshare-user --unshare-ipc --unshare-net --unshare-pid \
                --bind / / --proc /proc --cap-drop ALL -- /bin/sh -ec '
                test "$(cat fixture)" = data
                test ! -e outside
                if (echo changed > .git/config); then exit 1; fi
                if (echo changed > local-edit); then echo writable; else echo readonly; fi
            '
        "#,
    )
    .unwrap();
    for checkout in [Checkout::ReadOnly, Checkout::Edit] {
        let output = command(
            Path::new("/bin/sh"),
            Launch::Codex {
                checkout,
                network: Network::Offline,
            },
            &s.cwd,
            &s.home,
        )
        .unwrap()
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
        .await
        .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            if checkout == Checkout::Edit {
                "writable"
            } else {
                "readonly"
            }
        );
        assert_eq!(
            s.cwd.join("local-edit").exists(),
            checkout == Checkout::Edit
        );
        assert_eq!(
            fs::read_to_string(s.cwd.join(".git/config")).unwrap(),
            "original"
        );
        assert_eq!(fs::read_to_string(&s.secret).unwrap(), "sentinel");
    }
}

#[tokio::test]
async fn offline_project_tools_can_compile_with_the_system_cc() {
    if !Path::new("/usr/bin/cc").is_file()
        || !Path::new("/usr/include/stdio.h").is_file()
        || (!Path::new("/usr/bin/bwrap").is_file() && !Path::new("/bin/bwrap").is_file())
    {
        eprintln!("Skipping the compiler check. Install cc, libc headers and Bubblewrap.");
        return;
    }
    let s = Setup::new();
    fs::write(
        s.cwd.join("check.c"),
        "#include <limits.h>\n#include <stdio.h>\nint main(void) { puts(\"ok\"); return INT_MIN >= 0; }\n",
    )
    .unwrap();
    for compiler in ["/usr/bin/cc", "/usr/bin/c++"] {
        if !Path::new(compiler).is_file() {
            continue;
        }
        let result = command(Path::new("/bin/sh"), Launch::Mcp, &s.cwd, &s.home)
            .unwrap()
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .args([
                "-ec",
                r#"
                    test ! -e ../other-account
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
