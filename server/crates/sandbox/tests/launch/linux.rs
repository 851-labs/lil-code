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
    for edit in [false, true] {
        let output = command(
            Path::new("/bin/sh"),
            &["app-server"],
            &s.cwd,
            &s.home,
            edit,
            false,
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
            if edit { "writable" } else { "readonly" }
        );
        assert_eq!(s.cwd.join("local-edit").exists(), edit);
        assert_eq!(
            fs::read_to_string(s.cwd.join(".git/config")).unwrap(),
            "original"
        );
        assert_eq!(fs::read_to_string(&s.secret).unwrap(), "sentinel");
    }
}
