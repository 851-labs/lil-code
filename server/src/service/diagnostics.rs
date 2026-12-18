//! Return a small, shareable allowlist. Never copy raw manager output,
//! provider details, journal lines, paths, device IDs or HTTP errors.
use super::{
    Service,
    files::{UNIT_TEXT, read_private},
};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{process::Command, time::timeout};

async fn sandbox(path: &Path) -> bool {
    // Exercise user/mount/network namespaces without running a provider.
    let mut probe = Command::new(path);
    probe
        .env_clear()
        .args([
            "--die-with-parent",
            "--new-session",
            "--unshare-all",
            "--unshare-user",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--",
            "/usr/bin/true",
        ])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let outcome = timeout(Duration::from_secs(5), probe.status()).await;
    matches!(outcome, Ok(Ok(status)) if status.success())
}

impl Service {
    pub(super) async fn diagnostics(&self, bubblewrap: Option<&Path>) -> Value {
        let state = self.status().await.ok();
        let unit =
            read_private(&self.paths.unit, 8192).is_ok_and(|bytes| bytes == UNIT_TEXT.as_bytes());
        let encrypted = read_private(&self.paths.root.join("profile.cred"), 65536)
            .is_ok_and(|bytes| !bytes.is_empty());
        let available = match bubblewrap {
            Some(path) => sandbox(path).await,
            None => false,
        };
        let mut suggestions = Vec::new();
        match state.as_ref() {
            None => suggestions.push("Check your Linux login session and systemctl --user"),
            Some(s) if s["installed"] != true => suggestions.push("Install the user service"),
            Some(s) if s["healthy"] != true => suggestions
                .push("Check service logs, profile lock, passphrase and peer port before starting"),
            _ => {}
        }
        if !unit || !encrypted {
            suggestions.push("Check the managed unit and private encrypted credential. Reinstall with the existing profile if missing");
        }
        if !available {
            suggestions.push(
                "Check Bubblewrap and unprivileged user namespaces before enabling providers",
            );
        }
        json!({
            "cliVersion":env!("CARGO_PKG_VERSION"),"service":state,"unitMatches":unit,
            "encryptedCredentialPresent":encrypted, "sandboxAvailable":available,
            "suggestions":suggestions,
        })
    }
}
