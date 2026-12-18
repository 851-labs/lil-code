//! Linux grants a single read-only bind mount for the current Codex login.
#[cfg(target_os = "linux")]
use anyhow::Context;
use anyhow::{Result, ensure};
use std::{io, os::unix::fs::MetadataExt, path::Path};
use tokio::process::Command;

#[cfg(target_os = "linux")]
pub(super) fn platform(
    exe: &Path,
    home: &Path,
    cwd: &Path,
    network: bool,
    login: &Path,
) -> Result<Command> {
    let binary = ["/usr/bin/bwrap", "/bin/bwrap"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .context("Bubblewrap is required")?;
    let mut cmd = Command::new(binary);
    cmd.env_clear();
    linux_policy(&mut cmd, exe, home, cwd, network, login)?;
    Ok(cmd)
}

pub(super) fn linux_policy(
    cmd: &mut Command,
    exe: &Path,
    home: &Path,
    cwd: &Path,
    network: bool,
    login: &Path,
) -> Result<()> {
    // Empty namespace. Neither /bin nor /usr/bin, host sockets, user home
    // or the actual project are exposed. Disable nested mount namespaces.
    cmd.args([
        "--die-with-parent",
        "--new-session",
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--cap-drop",
        "ALL",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    let runtime = std::path::PathBuf::from(format!(
        "/tmp/codex-daemon-{}",
        rustix::process::geteuid().as_raw()
    ));
    for path in [home, cwd, exe] {
        ensure!(
            !path.starts_with(&runtime) && !runtime.starts_with(path),
            "Invalid worker path"
        );
    }
    cmd.args(["--perms", "0700", "--dir"]).arg(runtime);
    for path in [
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        "/etc/ld.so.cache",
        "/etc/localtime",
    ] {
        cmd.args(["--ro-bind-try", path, path]);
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
    let target = home.join(".codex/auth.json");
    match target.symlink_metadata() {
        Ok(m) => ensure!(
            m.is_file() && m.nlink() == 1 && m.len() == 0,
            "Unexpected local credentials"
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    cmd.arg("--ro-bind")
        .arg(exe)
        .arg(exe)
        .arg("--bind")
        .arg(home)
        .arg(home)
        .arg("--ro-bind")
        .arg(cwd)
        .arg(cwd)
        .arg("--ro-bind")
        .arg(login)
        .arg(target)
        .args(["--remount-ro", "/tmp", "--remount-ro", "/", "--"]);
    Ok(())
}
