//! Launch a trusted provider with a private account home, a single checkout
//! and no inherited environment. Its tools share its access, including any
//! credentials the supervisor adds. Network permission is process-wide.
use std::{
    fs::DirBuilder,
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    process::Stdio,
};

use anyhow::{Context, Result, ensure};
use tokio::process::Command;

// Only the native Claude launcher uses this exact prefix. Its arguments
// are fixed by the server and its checkout is an empty scratch directory.
pub(crate) const CLAUDE_ARGS: &[&str] = &["--restricted", "--strict-mcp-config"];

// Canonicalization resolves symlinks but preserves alternate mount paths,
// including /System/Volumes/Data on macOS. Compare actual directory identities.
pub(crate) fn contains(parent: &Path, child: &Path) -> io::Result<bool> {
    let root = parent.metadata()?;
    for path in child.ancestors() {
        let meta = path.metadata()?;
        if (root.dev(), root.ino()) == (meta.dev(), meta.ino()) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn overlaps(a: &Path, b: &Path) -> io::Result<bool> {
    let a = a.canonicalize()?;
    let b = b.canonicalize()?;
    Ok(contains(&a, &b)? || contains(&b, &a)?)
}

pub(crate) fn private_dir(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    // SAFETY: geteuid has no arguments or preconditions.
    let uid = unsafe { libc::geteuid() };
    ensure!(
        meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
        "Provider home must be a private directory owned by the server user"
    );
    Ok(())
}

// A regular file is the pointer at the root of a linked worktree. A symlink
// cannot be mounted safely by name, and a hard-linked pointer has aliases.
fn check_metadata(meta: &std::fs::Metadata) -> Result<()> {
    ensure!(
        meta.is_dir() || (meta.is_file() && meta.nlink() == 1),
        "Unexpected .git metadata type, refusing edit access"
    );
    Ok(())
}

pub(crate) fn command(
    executable: &Path,
    args: &[&str],
    cwd: &Path,
    home: &Path,
    edit: bool,
    network: bool,
) -> Result<Command> {
    ensure!(
        [executable, cwd, home].iter().all(|p| p.is_absolute()),
        "Provider paths must be absolute"
    );
    private_dir(home)?;
    if args == CLAUDE_ARGS {
        private_dir(cwd)?;
        ensure!(
            !edit && cwd.read_dir()?.next().is_none(),
            "Native Claude needs a private empty scratch directory"
        );
    }
    let home = home.canonicalize()?;
    let cwd = cwd.canonicalize()?;
    let executable = executable.canonicalize()?;
    ensure!(
        executable.is_file() && cwd.is_dir(),
        "Invalid provider binary or checkout"
    );
    ensure!(
        !overlaps(&home, &cwd)?,
        "Provider home and checkout must be disjoint"
    );
    if let Some(user) = std::env::home_dir().and_then(|p| p.canonicalize().ok()) {
        ensure!(
            !contains(&home, &user)? && !contains(&cwd, &user)?,
            "Refusing to grant the entire user home"
        );
    }
    if edit {
        ensure!(
            !cwd.iter().any(|part| part.eq_ignore_ascii_case(".git")),
            "Cannot grant edit access inside Git metadata"
        );
        match cwd.join(".git").symlink_metadata() {
            Ok(meta) => check_metadata(&meta)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }

    let mut cmd = platform(&executable, &cwd, &home, edit, network, args)?;
    cmd.current_dir(&cwd)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
        .env(
            "LANG",
            if cfg!(target_os = "macos") {
                "en_US.UTF-8"
            } else {
                "C.UTF-8"
            },
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    #[cfg(target_os = "macos")]
    if args.first() == Some(&"app-server") && network {
        cmd.env("CODEX_CA_CERTIFICATE", "/private/etc/ssl/cert.pem")
            .env("SSL_CERT_FILE", "/private/etc/ssl/cert.pem");
    }

    #[cfg(target_os = "macos")]
    if args == CLAUDE_ARGS && network {
        // The native CLI selects the macOS login Keychain by HOME and USER.
        // This changes only those labels. The sandbox permits writes to
        // scratch and denies access to the rest of the real home.
        let user = std::process::Command::new("/usr/bin/id")
            .arg("-un")
            .env_clear()
            .output()?;
        ensure!(user.status.success(), "Missing local user");
        let user = std::str::from_utf8(&user.stdout)?.trim();
        ensure!(!user.is_empty(), "Missing local user");
        cmd.env("HOME", std::env::home_dir().context("No user home")?)
            .env("USER", user)
            .env("LOGNAME", user);
    }

    // Create exactly one level. Never follow links left by previous runs.
    for (var, name) in [
        ("TMPDIR", "tmp"),
        ("CODEX_HOME", ".codex"),
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_CACHE_HOME", ".cache"),
        ("XDG_STATE_HOME", ".state"),
        ("XDG_DATA_HOME", ".data"),
    ] {
        let directory = home.join(name);
        if let Err(e) = DirBuilder::new().mode(0o700).create(&directory)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        private_dir(&directory)?;
        cmd.env(var, directory);
    }
    cmd.arg(executable).args(args);
    Ok(cmd)
}

#[cfg(target_os = "macos")]
fn platform(
    executable: &Path,
    cwd: &Path,
    home: &Path,
    edit: bool,
    network: bool,
    args: &[&str],
) -> Result<Command> {
    const PROGRAM: &str = "/usr/bin/sandbox-exec";
    ensure!(
        Path::new(PROGRAM).is_file(),
        "macOS sandbox-exec is unavailable"
    );
    // The profile is static. -D passes even quotes and parentheses as data.
    // Import only dyld startup rules, avoiding general file and IPC access.
    let mut policy = String::from(
        r##"
(version 1)
(deny default)
(import "dyld-support.sb")
(allow process-fork)
(allow signal (target self))
(allow sysctl-read)
(allow file-read-metadata
    (path-ancestors (param "HOME"))
    (path-ancestors (param "PROGRAM"))
    (path-ancestors (param "CHECKOUT"))
    (subpath "/opt/homebrew/opt" "/opt/homebrew/Cellar"))
(allow file-read* file-map-executable process-exec
    (subpath "/usr/bin" "/bin" "/usr/lib" "/System/Library")
    (literal (param "PROGRAM"))
    (subpath (param "HOME"))
    (subpath (param "CHECKOUT"))
    (literal "/opt/homebrew/bin/node")
    (regex #"^/opt/homebrew/Cellar/node/[^/]+/bin/node$"))
(allow file-read* file-map-executable
    (regex #"^/opt/homebrew/Cellar/[^/]+/[^/]+/lib/[^/]+\.dylib$"))
(allow file-read*
    (regex #"^/opt/homebrew/etc/openssl(@[0-9\.]+)?/openssl\.cnf$")
    (literal "/private/var/select/sh" "/dev/urandom" "/dev/random" "/dev/null")
    (subpath "/usr/share"))
(allow file-write-data (literal "/dev/null"))
(allow file-write* (subpath (param "HOME")))
"##,
    );
    if edit {
        // Match the directory, its descendants and the worktree pointer
        // itself, including nested repositories and case-insensitive names.
        policy.push_str(
            r##"
(allow file-write* (subpath (param "CHECKOUT")))
(deny file-write* file-link (regex #"/\.[gG][iI][tT](/|$)"))
"##,
        );
    }
    // Codex consults macOS managed configuration before config/read. Allow
    // resolution of /etc and synchronization of the one preferences domain.
    // This does not grant access to user login files or the keychain.
    if args.first() == Some(&"app-server") {
        policy.push_str(
            r#"
(allow file-read-metadata (literal "/etc"))
(allow mach-lookup (global-name "com.apple.cfprefsd.agent" "com.apple.cfprefsd.daemon"))
(allow ipc-posix-shm-read* (ipc-posix-name-prefix "apple.cfprefs."))
(allow user-preference-read (preference-domain "com.openai.codex"))
"#,
        );
    }
    if args == CLAUDE_ARGS && network {
        // macOS requires both Security IPC and read access to the login
        // Keychain. Only the official native CLI and Apple's security tool
        // may execute in this sandbox. Never grant this to a CLI wrapper.
        let valid = std::process::Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", r#"-R=anchor apple generic and identifier "com.anthropic.claude-code" and certificate leaf[subject.O] = "Anthropic PBC""#])
            .arg(executable).env_clear().stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
        ensure!(
            valid.success(),
            "A signed native Claude Code executable is required"
        );
        policy.push_str(
            r#"
(allow mach-lookup (global-name "com.apple.securityd.xpc" "com.apple.SecurityServer" "com.apple.securityd.general"))
(allow file-read* (literal "/private/var/run/systemkeychaincheck.done" (param "LOGIN_DB")))
(deny process-exec (require-not (require-any (literal (param "PROGRAM")) (literal "/usr/bin/security"))))
"#,
        );
    }
    // The supported OpenCode ACP runner starts its own password-protected
    // child service. Keep its listening permission on loopback only. A Codex
    // worker never needs this grant, even with outbound access enabled.
    if args == ["acp"] && network {
        policy.push_str(
            r#"
(allow network-bind network-inbound (local tcp "localhost:*"))
"#,
        );
    }
    if network {
        policy.push_str(r#"
(allow file-read-metadata (literal "/var" "/etc"))
(allow network-outbound (remote ip) (literal "/private/var/run/mDNSResponder"))
(allow mach-lookup (global-name "com.apple.dnssd.service" "com.apple.networkd" "com.apple.trustd"))
(allow file-read* (literal "/private/etc/hosts" "/private/etc/resolv.conf" "/private/etc/ssl/cert.pem"))
"#);
    }
    let mut cmd = Command::new(PROGRAM);
    for (name, path) in [("HOME", home), ("CHECKOUT", cwd), ("PROGRAM", executable)] {
        let path = path
            .to_str()
            .context("macOS sandbox requires UTF-8 paths")?;
        cmd.arg("-D").arg(format!("{name}={path}"));
    }
    if args == CLAUDE_ARGS && network {
        let db = std::env::home_dir()
            .context("No user home")?
            .canonicalize()?
            .join("Library/Keychains/login.keychain-db");
        cmd.arg("-D").arg(format!(
            "LOGIN_DB={}",
            db.to_str().context("Invalid keychain path")?
        ));
    }
    cmd.args(["-p", &policy]);
    Ok(cmd)
}

#[cfg(target_os = "linux")]
fn platform(
    executable: &Path,
    cwd: &Path,
    home: &Path,
    edit: bool,
    network: bool,
    args: &[&str],
) -> Result<Command> {
    let program = ["/usr/bin/bwrap", "/bin/bwrap"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .context("Bubblewrap is required for Linux providers")?;
    let mut cmd = Command::new(program);
    bubblewrap(
        &mut cmd,
        executable,
        cwd,
        home,
        edit,
        network,
        args.first() == Some(&"app-server"),
    )?;
    Ok(cmd)
}

#[cfg(any(target_os = "linux", test))]
fn bubblewrap(
    cmd: &mut Command,
    executable: &Path,
    cwd: &Path,
    home: &Path,
    edit: bool,
    network: bool,
    codex: bool,
) -> Result<()> {
    // Start with an empty namespace. No host home, process tree or /run sockets.
    cmd.args([
        "--die-with-parent",
        "--new-session",
        "--unshare-all",
        "--unshare-user",
        "--cap-drop",
        "ALL",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    if codex {
        // Codex invokes its own bubblewrap inside ours for tool commands.
        // It checks a fixed 0700 socket directory, even in stdio mode. Give
        // it an empty directory on our private tmpfs, never a host socket.
        // SAFETY: geteuid takes no arguments and has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let reserved = std::path::PathBuf::from(format!("/tmp/codex-daemon-{uid}"));
        for mount in [cwd, home, executable] {
            ensure!(
                !mount.starts_with(&reserved) && !reserved.starts_with(mount),
                "Cannot mount over the private Codex runtime directory"
            );
        }
        cmd.args(["--perms", "0700", "--dir"]).arg(reserved);
    } else {
        cmd.arg("--disable-userns");
    }
    let mut mounted = executable.starts_with(cwd) || executable.starts_with(home);
    for path in [
        "/bin",
        "/lib",
        "/lib64",
        "/usr/bin",
        "/usr/lib",
        "/usr/lib64",
        "/usr/share",
        "/usr/libexec",
        "/etc/ld.so.cache",
        "/etc/localtime",
    ] {
        cmd.args(["--ro-bind-try", path, path]);
        mounted |= executable.starts_with(path);
    }
    if network {
        cmd.arg("--share-net");
        for path in [
            "/etc/hosts",
            "/etc/resolv.conf",
            "/etc/nsswitch.conf",
            "/etc/ssl/certs",
            "/etc/pki/tls/certs",
        ] {
            cmd.args(["--ro-bind-try", path, path]);
        }
    }
    if !mounted {
        cmd.arg("--ro-bind").arg(executable).arg(executable);
    }
    cmd.arg("--bind")
        .arg(home)
        .arg(home)
        .arg(if edit { "--bind" } else { "--ro-bind" })
        .arg(cwd)
        .arg(cwd);
    if edit {
        // Overlay existing Git directories and pointer files read-only *after*
        // binding the editable checkout. Never use --ro-bind-try for metadata:
        // a disappearing source must abort startup. Skip links and never
        // descend into .git itself. Permission errors fail closed.
        let mut pending = vec![cwd.to_owned()];
        while let Some(folder) = pending.pop() {
            for entry in folder.read_dir()? {
                let entry = entry?;
                if entry.file_name().eq_ignore_ascii_case(".git") {
                    let path = entry.path();
                    check_metadata(&path.symlink_metadata()?)?;
                    cmd.arg("--ro-bind").arg(&path).arg(&path);
                } else if entry.file_type()?.is_dir() {
                    pending.push(entry.path());
                }
            }
        }
    }
    // A symlink to a missing sibling of a bind mount must not create a
    // shadow file in the namespace. Remount only the two synthetic parents.
    // Nested binds keep their own permissions, including the worker TMPDIR.
    cmd.args(["--remount-ro", "/tmp", "--remount-ro", "/"])
        .arg("--chdir")
        .arg(cwd)
        .arg("--");
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn platform(_: &Path, _: &Path, _: &Path, _: bool, _: bool, _: &[&str]) -> Result<Command> {
    anyhow::bail!("Provider sandbox unavailable on this platform")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        path::PathBuf,
    };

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

    #[test]
    fn linux_mounts_git_metadata_read_only_after_checkout() {
        let s = Setup::new();
        let root = s.cwd.join(".git");
        let nested = s.cwd.join("sub/.git");
        fs::create_dir(&root).unwrap();
        fs::create_dir(s.cwd.join("sub")).unwrap();
        fs::write(&nested, "gitdir: ../.git/modules/sub").unwrap();
        let mut cmd = Command::new("/usr/bin/bwrap");
        bubblewrap(
            &mut cmd,
            Path::new("/bin/sh"),
            &s.cwd,
            &s.home,
            true,
            false,
            false,
        )
        .unwrap();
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

    #[cfg(target_os = "macos")]
    #[test]
    fn alternate_mount_paths_cannot_hide_directory_overlap() {
        let s = Setup::new();
        let real = s.home.canonicalize().unwrap();
        let alias = Path::new("/System/Volumes/Data").join(real.strip_prefix("/").unwrap());
        if alias.is_dir() {
            assert!(overlaps(s._root.path(), &alias).unwrap());
            assert!(overlaps(&alias, s._root.path()).unwrap());
            assert!(!overlaps(&s.cwd, &alias).unwrap());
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

    #[cfg(target_os = "macos")]
    #[test]
    fn network_is_opt_in_and_paths_are_separate_arguments() {
        let s = Setup::new();
        for network in [false, true] {
            let cmd = s.shell("true", false, network).unwrap();
            let args: Vec<_> = cmd.as_std().get_args().collect();
            let policy = args.windows(2).find(|pair| pair[0] == "-p").unwrap()[1]
                .to_str()
                .unwrap();
            assert_eq!(policy.contains("network-outbound"), network);
            assert!(policy.contains("(deny default)"));
            assert!(!policy.contains("(allow default)"));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn codex_can_consult_managed_preferences_without_network_or_keychain_access() {
        let s = Setup::new();
        for mode in ["app-server", "acp", "other"] {
            let cmd =
                command(Path::new("/bin/sh"), &[mode], &s.cwd, &s.home, false, false).unwrap();
            let args: Vec<_> = cmd.as_std().get_args().collect();
            let policy = args.windows(2).find(|pair| pair[0] == "-p").unwrap()[1]
                .to_str()
                .unwrap();
            for rule in [
                "com.apple.cfprefsd.agent",
                "com.apple.cfprefsd.daemon",
                "apple.cfprefs.",
                "com.openai.codex",
            ] {
                assert_eq!(policy.contains(rule), mode == "app-server");
            }
            assert!(!policy.contains("user-preference-write"));
            assert!(!policy.contains("securityd"));
            assert!(!policy.contains("network-outbound"));
        }
    }

    #[cfg(target_os = "linux")]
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

    #[test]
    fn linux_plan_keeps_host_network_and_writes_opt_in() {
        let s = Setup::new();
        let exe = Path::new("/opt/agent/bin/tool");
        for edit in [false, true] {
            for network in [false, true] {
                let mut cmd = Command::new("/usr/bin/bwrap");
                bubblewrap(&mut cmd, exe, &s.cwd, &s.home, edit, network, false).unwrap();
                let args: Vec<_> = cmd.as_std().get_args().collect();
                assert!(args.iter().any(|a| *a == "--unshare-all"));
                assert!(args.iter().any(|a| *a == "--disable-userns"));
                assert_eq!(args.iter().any(|a| *a == "--share-net"), network);
                assert!(
                    args.windows(3)
                        .any(|a| a[0] == "--ro-bind" && a[1] == exe && a[2] == exe)
                );
                assert!(
                    args.windows(3)
                        .any(|a| a[0] == if edit { "--bind" } else { "--ro-bind" }
                            && a[1] == s.cwd
                            && a[2] == s.cwd)
                );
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
        let s = Setup::new();
        let exe = Path::new("/opt/agent/bin/claude");
        let mut cmd = Command::new("/usr/bin/bwrap");
        bubblewrap(&mut cmd, exe, &s.cwd, &s.home, false, false, false).unwrap();
        let args: Vec<_> = cmd.as_std().get_args().collect();
        let sources: Vec<_> = args
            .windows(2)
            .filter(|a| a[0] == "--bind" || a[0] == "--ro-bind")
            .map(|a| Path::new(a[1]))
            .collect();
        assert_eq!(sources, [exe, &s.home, &s.cwd]);
        assert!(!args.iter().any(|a| a.to_string_lossy().contains(".claude")));
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn macos_can_start_an_isolated_node_fixture() {
        if !Path::new("/opt/homebrew/bin/node").is_file() {
            return;
        }
        let s = Setup::new();
        let script = s.home.join("script.mjs");
        fs::write(
            &script,
            "#!/usr/bin/env node\nconsole.log('fixture ready')\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let output = command(&script, &[], &s.cwd, &s.home, false, false)
            .unwrap()
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"fixture ready\n");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn only_network_enabled_acp_can_start_a_private_local_service() {
        if !Path::new("/opt/homebrew/bin/node").is_file() {
            return;
        }
        let s = Setup::new();
        let script = s.home.join("service.mjs");
        fs::write(&script,r#"#!/usr/bin/env node
import http from 'node:http'
import {randomBytes} from 'node:crypto'
const secret = randomBytes(32).toString('base64url')
const local = http.createServer((req, res) => {
  res.statusCode = req.headers.authorization === 'Bearer ' + secret ? 204 : 401
  res.end()
})
local.on('error', e => process.exit(e.code === 'EPERM' || e.code === 'EACCES' ? 7 : 8))
local.listen(0, '127.0.0.1', () => {
  http.get({host: '127.0.0.1', port: local.address().port, headers: {Authorization: 'Bearer ' + secret}}, res => {
    local.close()
    process.exit(res.statusCode === 204 ? 0 : 9)
  })
})
"#).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        for (arg, network, expected) in
            [("acp", false, 7), ("app-server", true, 7), ("acp", true, 0)]
        {
            let mut cmd = command(&script, &[arg], &s.cwd, &s.home, false, network).unwrap();
            let output = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                cmd.stderr(Stdio::piped()).output(),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(
                output.status.code(),
                Some(expected),
                "{arg} network={network} {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
