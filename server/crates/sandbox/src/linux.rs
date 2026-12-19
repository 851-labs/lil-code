//! Linux Bubblewrap policy. The argument builder is also tested on macOS.
#[cfg(target_os = "linux")]
pub(super) mod claude;

use crate::{
    Checkout, Launch, Network, launcher,
    paths::{Paths, check_metadata},
};
use anyhow::{Context, Result, ensure};
use std::path::Path;
use tokio::process::Command;

pub(super) fn command(paths: &Paths, launch: Launch) -> Result<Command> {
    #[cfg(target_os = "linux")]
    if matches!(launch, Launch::SignIn) {
        native_binary(&paths.executable).context("Expected a trusted native CLI")?;
    }
    let program = ["/usr/bin/bwrap", "/bin/bwrap"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .context("Bubblewrap is required for Linux providers")?;
    let mut cmd = launcher(program, paths);
    bubblewrap(&mut cmd, paths, launch)?;
    Ok(cmd)
}

#[cfg(target_os = "linux")]
fn native_binary(path: &Path) -> Result<()> {
    use std::{fs::File, io::Read, os::unix::fs::MetadataExt};

    // Linux has no macOS code-signing check. Trust in this exact binary is
    // granted by the owner at launch. Reject wrappers and writable images.
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file() && meta.mode() & 0o111 != 0 && meta.mode() & 0o6022 == 0);
    ensure!(meta.uid() == 0 || meta.uid() == rustix::process::geteuid().as_raw());
    let mut magic = [0; 4];
    File::open(path)?.read_exact(&mut magic)?;
    ensure!(&magic == b"\x7fELF");
    Ok(())
}

fn bubblewrap(cmd: &mut Command, paths: &Paths, launch: Launch) -> Result<()> {
    let Paths {
        executable,
        cwd,
        home,
    } = paths;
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
    if matches!(launch, Launch::Codex { .. }) {
        // Codex invokes its own bubblewrap inside ours for tool commands.
        // It checks a fixed 0700 socket directory, even in stdio mode. Give
        // it an empty directory on our private tmpfs, never a host socket.
        let uid = rustix::process::geteuid().as_raw();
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
    if matches!(
        launch,
        Launch::Mcp | Launch::ProjectCommand | Launch::Codex { .. } | Launch::OpenCode { .. }
    ) {
        system_compilers(cmd);
    }
    if launch.network() == Network::Enabled {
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
    let checkout = launch.checkout();
    cmd.arg("--bind")
        .arg(home)
        .arg(home)
        .arg(match checkout {
            Checkout::Edit => "--bind",
            Checkout::ReadOnly => "--ro-bind",
        })
        .arg(cwd)
        .arg(cwd);
    if checkout == Checkout::Edit {
        protect_git_metadata(cmd, cwd)?;
    }
    #[cfg(target_os = "linux")]
    if matches!(launch, Launch::Claude(crate::ClaudeLogin::Dedicated)) {
        claude::grant(cmd, paths)?;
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

fn system_compilers(cmd: &mut Command) {
    let headers = Path::new("/usr/include");
    if headers.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        cmd.arg("--ro-bind").arg(headers).arg(headers);
    }
    // Debian points /usr/bin/cc and c++ through /etc/alternatives. Rebuild
    // just those links to binaries already inside the namespace. Never bind
    // the alternatives directory or grant access to a new compiler location.
    for name in ["cc", "c++"] {
        let link = Path::new("/etc/alternatives").join(name);
        if let Ok(target) = link.canonicalize()
            && (target.starts_with("/usr/bin") || target.starts_with("/usr/lib"))
            && target.is_file()
        {
            cmd.arg("--symlink").arg(target).arg(link);
        }
    }
}

fn protect_git_metadata(cmd: &mut Command, cwd: &Path) -> Result<()> {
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
    Ok(())
}

#[cfg(test)]
mod tests;
