//! Local ChatGPT login for a trusted, native Codex binary. No checkout,
//! environment executors, keychain, login RPC, user config or shell. The only
//! grant outside a private thread home is a read-only view of Codex's own
//! default login file. Lil Code never opens or serializes that file.
//!
//! Protocol baseline: openai/codex rust-v0.178.0, app-server-protocol/src/
//! protocol/v2/{thread,turn}.rs. An empty environments list disables execution.
//! Unlike thread/start, thread/resume needs an explicit settings update.

use super::{Peer, Task, codex::rpc};
use crate::sandbox;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    process::Stdio,
};
use tokio::process::Command;

const DISABLED: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "view_image",
    "hooks",
    "apps",
    "plugins",
    "multi_agent",
    "code_mode",
    "js_repl",
    "memories",
    "image_generation",
    "browser_use",
    "computer_use",
];

pub(crate) fn native_configuration_valid(result: &Value) -> bool {
    let c = &result["config"];
    c["cli_auth_credentials_store"] == "file"
        && c["sandbox_mode"] == "read-only"
        && c["approval_policy"] == "never"
        && c["model_provider"] == "openai"
        && c["web_search"] == "disabled"
        && DISABLED.iter().all(|k| c["features"][*k] == false)
        && ["openai_base_url", "notify", "model_instructions_file"]
            .iter()
            .all(|k| c[*k].is_null())
        && (c["chatgpt_base_url"].is_null()
            || c["chatgpt_base_url"] == "https://chatgpt.com/backend-api/")
        && ["model_providers", "mcp_servers", "hooks", "plugins"]
            .iter()
            .all(|k| c[*k].is_null() || c[*k].as_object().is_some_and(|v| v.is_empty()))
}

// Check each directory component created beneath the trusted profile. API-key
// workers must never get the home containing the provider's login reference.
pub(super) fn directory(path: &Path) -> Result<()> {
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(path)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    sandbox::private_dir(path)?;
    ensure!(
        path.canonicalize()? == path,
        "Unexpected native worker path"
    );
    Ok(())
}

/// A cancelled spawn can finish on the blocking pool. Return this guard
/// alongside the command so a dropped result also removes the login link.
pub(super) struct LoginView(std::path::PathBuf);

impl LoginView {
    pub(super) fn for_home(home: &Path) -> Self {
        Self(home.join(".codex/auth.json"))
    }
}

impl Drop for LoginView {
    fn drop(&mut self) {
        if self.0.is_symlink() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

pub(crate) fn command(
    executable: &Path,
    home: &Path,
    cwd: &Path,
    network: bool,
) -> Result<Command> {
    // No inherited CODEX_HOME, alternative credential stores or fallback API keys.
    let owner = std::env::home_dir()
        .context("reauth_required")?
        .canonicalize()?;
    let login = owner.join(".codex/auth.json");
    let mut cmd = restricted(executable, home, cwd, network, &login)?;
    configure(&mut cmd);
    Ok(cmd)
}

fn restricted(
    executable: &Path,
    home: &Path,
    cwd: &Path,
    network: bool,
    login: &Path,
) -> Result<Command> {
    ensure!(
        executable.is_absolute() && home.is_absolute() && cwd.is_absolute(),
        "Absolute native worker paths required"
    );
    let exe = executable.canonicalize()?;
    let source = login.parent().context("reauth_required")?;
    let meta = login.symlink_metadata().context("reauth_required")?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    let uid = unsafe { libc::geteuid() };
    ensure!(
        meta.is_file()
            && meta.uid() == uid
            && meta.nlink() == 1
            && meta.mode() & 0o400 != 0
            && meta.mode() & 0o077 == 0
            && source.canonicalize()? == source,
        "reauth_required"
    );
    for dir in [home, cwd] {
        sandbox::private_dir(dir)?;
        ensure!(
            dir.canonicalize()? == dir && !sandbox::overlaps(dir, source)? && !exe.starts_with(dir),
            "Invalid native worker directory"
        );
    }
    ensure!(
        exe.is_file() && !sandbox::overlaps(home, cwd)? && fs::read_dir(cwd)?.next().is_none(),
        "Native worker requires a private empty working directory"
    );

    let private = home.join(".codex");
    let tmp = home.join("tmp");
    directory(&private)?;
    directory(&tmp)?;
    // A persisted native session may only resume inside its own private home.
    // Never load settings, hooks, skills or project instructions left there.
    for file in [
        "config.toml",
        "hooks.json",
        "AGENTS.md",
        "AGENTS.override.md",
        "instructions.md",
    ] {
        ensure!(
            matches!(private.join(file).symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound),
            "Untrusted native worker configuration"
        );
    }
    let mut cmd = platform(&exe, home, cwd, network, login)?;
    cmd.current_dir(cwd)
        .env("HOME", home)
        .env("CODEX_HOME", private)
        // Codex 0.178 exchanges a refresh token *before* persisting its
        // replacement (login/src/auth/manager.rs). A read-only mount alone
        // could invalidate the owner's login. These provider overrides have
        // no host or HTTP transport. Renewal stays with the owner in Codex.
        .env("CODEX_REFRESH_TOKEN_URL_OVERRIDE", "about:blank")
        .env("CODEX_REVOKE_TOKEN_URL_OVERRIDE", "about:blank")
        .env("TMPDIR", tmp)
        .env("PATH", "/nonexistent")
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
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .arg(exe);
    Ok(cmd)
}

fn configure(cmd: &mut Command) {
    cmd.args(["app-server", "--stdio", "--strict-config"]);
    for config in [
        r#"cli_auth_credentials_store="file""#,
        r#"model_provider="openai""#,
        r#"sandbox_mode="read-only""#,
        r#"approval_policy="never""#,
        r#"web_search="disabled""#,
        "allow_login_shell=false",
        "include_environment_context=false",
        "project_doc_max_bytes=0",
    ] {
        cmd.args(["-c", config]);
    }
    for flag in DISABLED.iter().chain(
        [
            "shell_snapshot",
            "shell_snapshot_v2",
            "plugin_hooks",
            "request_permissions_tool",
            "multi_env_copy_file",
            "multi_agent_v2",
            "remote_control",
        ]
        .iter(),
    ) {
        cmd.arg("-c").arg(format!("features.{flag}=false"));
    }
}

#[cfg(target_os = "macos")]
fn platform(exe: &Path, home: &Path, cwd: &Path, network: bool, login: &Path) -> Result<Command> {
    use std::os::unix::fs::symlink;
    let link = home.join(".codex/auth.json");
    if let Err(e) = symlink(login, &link)
        && (e.kind() != io::ErrorKind::AlreadyExists || fs::read_link(&link)? != login)
    {
        return Err(e.into());
    }
    // Only the configured native image can be exec'd. No fork, shell,
    // keychain service, checkout mount, or read grant for the user's home.
    let mut policy = String::from(
        r#"
(version 1)
(deny default)
(import "dyld-support.sb")
(allow process-exec (literal (param "PROGRAM")))
(deny process-fork)
(allow signal (target self))
(allow sysctl-read)
(allow file-read-metadata
    (path-ancestors (param "PROGRAM"))
    (path-ancestors (param "HOME"))
    (path-ancestors (param "WORK"))
    (path-ancestors (param "LOGIN"))
    (literal "/etc"))
(allow file-read* file-map-executable
    (literal (param "PROGRAM"))
    (subpath "/usr/lib" "/System/Library"))
(allow file-read*
    (literal (param "LOGIN") "/dev/null" "/dev/urandom" "/dev/random")
    (subpath (param "WORK") (param "HOME") "/usr/share"))
(allow file-write* (subpath (param "HOME")))
(deny file-write* (literal (param "LOGIN")))
(allow file-write-data (literal "/dev/null"))
(allow mach-lookup (global-name "com.apple.cfprefsd.agent" "com.apple.cfprefsd.daemon"))
(allow ipc-posix-shm-read* (ipc-posix-name-prefix "apple.cfprefs."))
(allow user-preference-read (preference-domain "com.openai.codex"))
"#,
    );
    if network {
        policy.push_str(r#"
(allow file-read-metadata (literal "/var"))
(allow network-outbound (remote ip) (literal "/private/var/run/mDNSResponder"))
(allow mach-lookup (global-name "com.apple.dnssd.service" "com.apple.networkd" "com.apple.trustd"))
(allow file-read* (literal "/private/etc/hosts" "/private/etc/resolv.conf" "/private/etc/ssl/cert.pem"))
"#);
    }
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.env_clear();
    for (name, path) in [
        ("PROGRAM", exe),
        ("HOME", home),
        ("WORK", cwd),
        ("LOGIN", login),
    ] {
        cmd.arg("-D").arg(format!(
            "{name}={}",
            path.to_str().context("Invalid worker path")?
        ));
    }
    if network {
        // Point rustls at Apple's public CA bundle without opening Keychain.
        cmd.env("CODEX_CA_CERTIFICATE", "/private/etc/ssl/cert.pem")
            .env("SSL_CERT_FILE", "/private/etc/ssl/cert.pem");
    }
    cmd.args(["-p", &policy]);
    Ok(cmd)
}

#[cfg(target_os = "linux")]
fn platform(exe: &Path, home: &Path, cwd: &Path, network: bool, login: &Path) -> Result<Command> {
    let binary = ["/usr/bin/bwrap", "/bin/bwrap"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .context("Bubblewrap is required")?;
    let mut cmd = Command::new(binary);
    cmd.env_clear();
    linux_policy(&mut cmd, exe, home, cwd, network, login)?;
    Ok(cmd)
}

#[cfg(any(target_os = "linux", test))]
fn linux_policy(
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
    // SAFETY: geteuid takes no arguments and has no preconditions.
    let runtime =
        std::path::PathBuf::from(format!("/tmp/codex-daemon-{}", unsafe { libc::geteuid() }));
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

/// Discovery and launch must agree on whether a visible model accepts text.
pub(crate) fn text_model(model: &Value) -> Option<&str> {
    let name = model["model"].as_str()?;
    if name.is_empty()
        || name.len() > 256
        || model["hidden"] != false
        || !model["inputModalities"]
            .as_array()?
            .iter()
            .any(|s| s == "text")
    {
        return None;
    }
    Some(name)
}

// Do not persist account/read metadata. The effective identity remains the
// device owner's currently signed-in Codex account, not a bearer credential.
pub(super) async fn select_model(io: &mut Peer, task: &Task, config: &Value) -> Result<String> {
    ensure!(
        !task.edit && task.credential.is_empty() && native_configuration_valid(config),
        "sandbox_unavailable"
    );
    let result = rpc(io, 3, "account/read", json!({"refreshToken":false}), None)
        .await
        .context("reauth_required")?;
    ensure!(
        result["account"]["type"] == "chatgpt" && result["requiresOpenaiAuth"] == true,
        "reauth_required"
    );

    // No unlisted/hidden model overrides or automatic provider fallback.
    let mut cursor = Value::Null;
    for n in 20..36 {
        let mut params = json!({"modelProvider":"openai","includeHidden":false,"limit":100});
        if !cursor.is_null() {
            params["cursor"] = cursor;
        }
        let page = rpc(io, n, "model/list", params, None).await?;
        for model in page["data"].as_array().context("model_unavailable")? {
            if let Some(name) = text_model(model)
                && (task.image_urls.is_empty()
                    || model["inputModalities"]
                        .as_array()
                        .is_some_and(|m| m.iter().any(|s| s == "image")))
                && task.effort.is_none_or(|level| {
                    model["supportedReasoningEfforts"]
                        .as_array()
                        .is_some_and(|options| {
                            options
                                .iter()
                                .any(|e| e["reasoningEffort"] == level.as_str())
                        })
                })
                && task
                    .model
                    .as_deref()
                    .map_or_else(|| model["isDefault"] == true, |chosen| chosen == name)
            {
                return Ok(name.to_owned());
            }
        }
        cursor = page["nextCursor"].clone();
        if cursor
            .as_str()
            .is_none_or(|s| s.is_empty() || s.len() > 4096)
        {
            break;
        }
    }
    bail!("model_unavailable")
}

// Verify a live readback on start AND resume. Missing/null is not proof that
// Codex understood the experimental empty environment selector.
pub(super) async fn verify_thread(
    io: &mut Peer,
    thread: &str,
    task: &Task,
    model: &str,
) -> Result<()> {
    if task.session.is_some() {
        rpc(
            io,
            6,
            "thread/settings/update",
            json!({
                "threadId":thread,"environments":[],"approvalPolicy":"never",
                "sandboxPolicy":{"type":"readOnly","networkAccess":false}
            }),
            None,
        )
        .await
        .context("sandbox_unavailable")?;
    }
    let read = rpc(
        io,
        7,
        "thread/read",
        json!({"threadId":thread,"includeTurns":false}),
        None,
    )
    .await
    .context("sandbox_unavailable")?;
    let live = &read["thread"];
    ensure!(
        live["id"] == thread
            && live["cwd"] == json!(task.cwd)
            && live["modelProvider"] == "openai"
            && live["model"] == model
            && live["environments"] == json!([]),
        "sandbox_unavailable"
    );
    Ok(())
}

fn text_item(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some("agentMessage" | "userMessage" | "reasoning" | "contextCompaction")
    )
}

// User text is only released after verify_thread. A native worker never
// accepts callback requests or returns tool output, even on early frames.
pub(super) fn validate_frame(frame: &Value, active: bool) -> Result<()> {
    // Some peers include snapshots of items in the acknowledgement or
    // terminal frame, without separate item/started notifications.
    for turn in [&frame["result"]["turn"], &frame["params"]["turn"]] {
        if let Some(items) = turn.get("items") {
            ensure!(
                items
                    .as_array()
                    .is_some_and(|items| items.iter().all(text_item)),
                "sandbox_unavailable"
            );
        }
    }
    let Some(method) = frame["method"].as_str() else {
        ensure!(frame.get("method").is_none(), "sandbox_unavailable");
        return Ok(());
    };
    let p = &frame["params"];
    match method {
        "account/updated" if p["authMode"] != "chatgpt" => bail!("reauth_required"),
        "account/login/completed" | "account/chatgptAuthTokens/refresh" => bail!("reauth_required"),
        "error" if p["error"]["codexErrorInfo"] == "unauthorized" => bail!("reauth_required"),
        "turn/completed" if p["turn"]["error"]["codexErrorInfo"] == "unauthorized" => {
            bail!("reauth_required")
        }
        _ => {}
    }
    ensure!(frame.get("id").is_none(), "sandbox_unavailable");
    match method {
        "thread/settings/updated" if active => {
            let settings = &p["threadSettings"];
            ensure!(
                settings["environments"] == json!([])
                    && settings["sandboxPolicy"]["type"] == "readOnly"
                    && settings["sandboxPolicy"]["networkAccess"] == false
                    && settings["approvalPolicy"] == "never"
                    && settings["modelProvider"] == "openai",
                "sandbox_unavailable"
            );
        }
        "item/started" | "item/completed" => ensure!(text_item(&p["item"]), "sandbox_unavailable"),
        "item/agentMessage/delta"
        | "item/reasoning/summaryTextDelta"
        | "item/reasoning/summaryPartAdded"
        | "item/reasoning/textDelta" => {}
        "turn/diff/updated" | "turn/plan/updated" => bail!("sandbox_unavailable"),
        _ if method.starts_with("item/") || method.starts_with("hook/") => {
            bail!("sandbox_unavailable")
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        App,
        db::Db,
        uid,
        worker::{Filter, Interrupted, Providers, Sink, Transcript, codex},
    };
    use lil_code_protocol::{Item, Status, Thread, Turn};
    use std::{
        io::{BufRead, Write},
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
        sync::{Arc, Mutex},
        time::Duration,
    };
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        time::timeout,
    };

    fn config() -> Value {
        let mut c = json!({"cli_auth_credentials_store":"file","model_provider":"openai",
            "approval_policy":"never","sandbox_mode":"read-only","web_search":"disabled"});
        for flag in DISABLED {
            c["features"][*flag] = json!(false);
        }
        json!({"config":c})
    }

    #[test]
    fn reject_custom_providers_tools_and_missing_controls() {
        assert!(native_configuration_valid(&config()));
        let mut installed = config();
        installed["config"]["chatgpt_base_url"] = json!("https://chatgpt.com/backend-api/");
        assert!(native_configuration_valid(&installed));
        for (field, value) in [
            ("model_provider", json!("other")),
            ("hooks", json!({"run":"sample"})),
            ("mcp_servers", json!({"runner":{}})),
            ("openai_base_url", json!("https://example.invalid")),
            ("chatgpt_base_url", json!("https://example.invalid")),
            ("approval_policy", json!("on-request")),
            ("cli_auth_credentials_store", json!("auto")),
            ("features", json!(null)),
        ] {
            let mut settings = config();
            settings["config"][field] = value;
            assert!(!native_configuration_valid(&settings), "{field}");
        }
        let mut launch = Command::new("fixture");
        configure(&mut launch);
        let args: Vec<_> = launch.as_std().get_args().collect();
        assert!(args.iter().any(|s| *s == "--stdio"));
        for flag in DISABLED {
            let mut settings = config();
            settings["config"]["features"][*flag] = json!(true);
            assert!(!native_configuration_valid(&settings), "{flag}");
            let expected = format!("features.{flag}=false");
            assert!(args.iter().any(|s| *s == expected.as_str()));
        }
    }

    #[test]
    fn no_native_tools_callbacks_executor_drift_or_auth_mutation() {
        for frame in [
            json!({"id":1,"method":"item/commandExecution/requestApproval"}),
            json!({"id":1,"method":"item/tool/requestUserInput"}),
            json!({"id":1,"method":"account/chatgptAuthTokens/refresh"}),
            json!({"method":"account/updated","params":{"authMode":"apikey"}}),
            json!({"method":"item/completed","params":{"item":{"type":"mcpToolCall"}}}),
            json!({"method":"thread/settings/updated","params":{"threadSettings":{"environments":[{}]}}}),
            json!({"method":"turn/completed","params":{"turn":{"items":[{"type":"fileChange"}]}}}),
            json!({"id":5,"result":{"turn":{"items":[{"type":"commandExecution"}]}}}),
        ] {
            assert!(validate_frame(&frame, true).is_err());
        }
        assert!(validate_frame(&json!({"method":"turn/completed","params":{"turn":{"items":[{"type":"agentMessage"}]}}}),true).is_ok());
    }

    #[test]
    fn native_uses_no_checkout_or_shell_on_linux() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let cwd = tmp.path().join("empty");
        let src = tmp.path().join("mock-login");
        for network in [false, true] {
            let mut plan = Command::new("/usr/bin/bwrap");
            linux_policy(
                &mut plan,
                Path::new("/opt/fixture"),
                &home,
                &cwd,
                network,
                &src,
            )
            .unwrap();
            let args: Vec<_> = plan.as_std().get_args().collect();
            assert!(args.contains(&std::ffi::OsStr::new("--disable-userns")));
            assert_eq!(args.contains(&std::ffi::OsStr::new("--share-net")), network);
            assert!(!args.iter().any(|s| *s == "/bin" || *s == "/usr/bin"));
            assert!(args.windows(3).any(|a| a[0] == "--ro-bind"
                && a[1] == src
                && a[2] == home.join(".codex/auth.json")));
            assert!(
                args.windows(3)
                    .any(|a| a[0] == "--ro-bind" && a[1] == cwd && a[2] == cwd)
            );
        }
    }

    // Run the test binary itself as a native, dependency-free stdio peer.
    // No login or installed provider is accessed, even in the parent process.
    #[test]
    #[ignore = "invoked only inside native_scripted_turns under the platform sandbox"]
    fn scripted_peer() {
        let Ok(case) = std::env::var("LIL_TEST_SCENARIO") else {
            return;
        };
        let cwd = std::env::current_dir().unwrap();
        let home = std::env::home_dir().unwrap();
        assert_eq!(std::env::var("PATH").unwrap(), "/nonexistent");
        assert!(std::env::var_os("OPENAI_API_KEY").is_none());
        assert!(std::env::var_os("CODEX_API_KEY").is_none());
        for key in [
            "CODEX_REFRESH_TOKEN_URL_OVERRIDE",
            "CODEX_REVOKE_TOKEN_URL_OVERRIDE",
        ] {
            let uri = reqwest::Url::parse(&std::env::var(key).unwrap()).unwrap();
            assert_eq!(uri.scheme(), "about");
            assert!(uri.host().is_none());
        }
        assert!(
            std::process::Command::new("/bin/sh")
                .args(["-c", "true"])
                .status()
                .is_err()
        );
        assert!(fs::write(cwd.join("unexpected"), "x").is_err());
        assert!(fs::read(cwd.parent().unwrap().join("source/config.toml")).is_err());
        let link = home.join(".codex/auth.json");
        assert_eq!(link.metadata().unwrap().len(), 8);
        assert!(fs::File::options().write(true).open(link).is_err());
        println!("\nready");
        let mut resumed = false;
        let mut verified = false;
        let mut model_selected = false;
        for line in std::io::stdin().lock().lines() {
            let msg: Value = serde_json::from_str(&line.unwrap()).unwrap();
            let p = &msg["params"];
            let reply = |result: Value| println!("{}", json!({"id":msg["id"],"result":result}));
            let thread = "fixture";
            let model = if case == "resume" { "other" } else { "sample" };
            match msg["method"].as_str().unwrap() {
                "initialize" => reply(json!({"userAgent":"fixture"})),
                "initialized" => {}
                "config/read" => {
                    assert_eq!(p["cwd"], json!(cwd));
                    reply(config())
                }
                "account/read" => {
                    assert_eq!(*p, json!({"refreshToken":false}));
                    let account = match case.as_str() {
                        "logged-out" => Value::Null,
                        "api-key" => json!({"type":"apiKey"}),
                        _ => {
                            json!({"type":"chatgpt","email":"ignored@example.invalid","planType":"plus"})
                        }
                    };
                    reply(json!({"account":account,"requiresOpenaiAuth":true}))
                }
                "model/list" => {
                    assert_eq!(p["modelProvider"], "openai");
                    assert_eq!(p["includeHidden"], false);
                    if p["cursor"].is_null() {
                        reply(
                            json!({"data":[{"model":"sample","isDefault":true,"hidden":false,"inputModalities":["text"]}],"nextCursor":"more"}),
                        );
                    } else {
                        assert_eq!(p["cursor"], "more");
                        reply(
                            json!({"data":[{"model":"other","isDefault":false,"hidden":false,"inputModalities":["text"]}],"nextCursor":null}),
                        );
                    }
                    model_selected = true;
                }
                "thread/start" | "thread/resume" => {
                    assert!(model_selected);
                    assert_eq!(p["model"], model);
                    assert_eq!(p["sandbox"], "read-only");
                    assert_eq!(p["approvalPolicy"], "never");
                    assert_eq!(p["cwd"], json!(cwd));
                    if case == "resume" {
                        assert_eq!(msg["method"], "thread/resume");
                        assert_eq!(p["threadId"], thread);
                        assert_eq!(p["excludeTurns"], true);
                        resumed = true;
                    } else {
                        assert_eq!(msg["method"], "thread/start");
                        assert_eq!(p["environments"], json!([]));
                    }
                    reply(
                        json!({"thread":{"id":thread},"model":model,"modelProvider":"openai","cwd":cwd,
                        "approvalPolicy":"never","approvalsReviewer":"user","sandbox":{"type":"readOnly","networkAccess":false}}),
                    )
                }
                "thread/settings/update" => {
                    assert!(resumed);
                    assert_eq!(p["environments"], json!([]));
                    resumed = false;
                    reply(json!({}));
                }
                "thread/read" => {
                    assert!(!resumed);
                    let envs = if case == "executor" {
                        json!([{"environmentId":"local"}])
                    } else {
                        json!([])
                    };
                    reply(
                        json!({"thread":{"id":thread,"model":model,"modelProvider":"openai","cwd":cwd,"environments":envs}}),
                    );
                    verified = true;
                }
                "turn/start" => {
                    assert!(verified);
                    assert_eq!(p["environments"], json!([]));
                    assert_eq!(p["model"], model);
                    assert_eq!(p["input"], json!([{"type":"text","text":"test message"}]));
                    assert_eq!(
                        p["sandboxPolicy"],
                        json!({"type":"readOnly","networkAccess":false})
                    );
                    if case == "tool" {
                        println!(
                            "{}",
                            json!({"method":"item/started","params":{"threadId":thread,"turnId":"t","item":{"id":"bad","type":"commandExecution"}}})
                        );
                        continue;
                    }
                    println!(
                        "{}",
                        json!({"method":"item/agentMessage/delta","params":{"threadId":thread,"turnId":"t","itemId":"msg","delta":"hello"}})
                    );
                    reply(json!({"turn":{"id":"t","status":"inProgress"}}));
                    if case == "cancel" {
                        continue;
                    }
                    println!(
                        "{}",
                        json!({"method":"item/completed","params":{"threadId":thread,"turnId":"t","item":{"id":"msg","type":"agentMessage","text":"hello world"}}})
                    );
                    let status = if case == "interrupt" {
                        "interrupted"
                    } else {
                        "completed"
                    };
                    println!(
                        "{}",
                        json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"t","status":status}}})
                    );
                }
                _ => panic!("unexpected native method"),
            }
        }
    }

    #[tokio::test]
    async fn native_scripted_turns() {
        #[cfg(target_os = "linux")]
        if !Path::new("/usr/bin/bwrap").is_file() && !Path::new("/bin/bwrap").is_file() {
            assert!(
                platform(
                    Path::new("/fixture"),
                    Path::new("/home"),
                    Path::new("/empty"),
                    false,
                    Path::new("/login")
                )
                .is_err()
            );
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("private");
        let cwd = root.join("empty");
        let source = root.join("source");
        for dir in [&home, &cwd, &source] {
            directory(dir).unwrap();
        }
        let login = source.join("mock-login");
        let exe = std::env::current_exe().unwrap();
        fs::write(source.join("config.toml"), "private").unwrap();
        assert!(restricted(&exe, &home, &cwd, false, &login).is_err());
        fs::File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&login)
            .unwrap()
            .write_all(b"sentinel")
            .unwrap();
        fs::set_permissions(&login, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(restricted(&exe, &home, &cwd, false, &login).is_err());
        fs::set_permissions(&login, fs::Permissions::from_mode(0o600)).unwrap();
        let db = Db::open(&root.join("db"), "synthetic profile only").unwrap();
        let owner = db.id();
        let app = Arc::new(App {
            db: Mutex::new(db),
            net: None,
            shutdown: Default::default(),
            pairing: Mutex::default(),
            dispatches: Default::default(),
            terminals: Default::default(),
            mcp_slots: tokio::sync::Semaphore::new(4),
            providers: Providers::default(),
            running: Mutex::default(),
            owner: [0; 32],
            bus: tokio::sync::broadcast::channel(64).0,
        });
        let thread_id = uid();
        for case in [
            "start",
            "resume",
            "logged-out",
            "api-key",
            "unlisted",
            "executor",
            "tool",
            "interrupt",
            "cancel",
        ] {
            let thread:Thread=serde_json::from_value(json!({
                "threadId":thread_id,"projectId":"p","ownerId":owner,"turnId":uid(),"title":"Sample",
                "agent":"codex","location":{"kind":"local"},"access":"read","status":"running","updatedAt":0
            })).unwrap();
            let turn = Turn {
                thread_id: thread_id.clone(),
                owner_id: owner.clone(),
                turn_id: thread.turn_id.clone(),
                number: 1,
                status: Status::Running,
                error: None,
            };
            let session = {
                let db = app.lock().unwrap();
                db.put("thread", &thread_id, &thread).unwrap();
                db.put("turn", &thread.turn_id, &turn).unwrap();
                (case == "resume")
                    .then(|| db.local::<String>("session", &thread_id).unwrap().unwrap())
            };
            let task = Task {
                prompt: "test message".into(),
                session,
                cwd: cwd.clone(),
                edit: false,
                native_login: true,
                credential: Default::default(),
                effort: None,
                image_urls: vec![],
                model: match case {
                    "resume" => Some("other".into()),
                    "unlisted" => Some("unknown".into()),
                    _ => None,
                },
            };
            let mut child = restricted(&exe, &home, &cwd, false, &login)
                .unwrap()
                .args([
                    "--ignored",
                    "--exact",
                    "worker::native_codex::tests::scripted_peer",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("LIL_TEST_SCENARIO", case)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap();
            let mut reader = BufReader::new(child.stdout.take().unwrap());
            timeout(Duration::from_secs(4), async {
                loop {
                    let mut line = String::new();
                    assert_ne!(
                        reader.read_line(&mut line).await.unwrap(),
                        0,
                        "Fixture startup failed: {case}"
                    );
                    if line.trim() == "ready" {
                        break;
                    }
                }
            })
            .await
            .unwrap();
            let mut peer = Peer {
                native_login: true,
                key: Default::default(),
                filter: Filter::default(),
                metadata: Default::default(),
                buffer: Vec::new(),
                input: child.stdin.take().unwrap(),
                reader,
                output: Transcript {
                    sink: Sink {
                        app: app.clone(),
                        thread,
                        folder: cwd.clone(),
                    },
                    tail: None,
                    position: 1,
                    bytes: 0,
                },
            };
            let result=timeout(Duration::from_secs(4),async{
                let mut bus=app.bus.subscribe();
                let mut run=Box::pin(codex::run(&mut peer,&task));
                if case=="cancel" {
                    loop {
                        tokio::select!{
                            result=&mut run=>panic!("premature completion: {result:?}"),
                            _=bus.recv()=>if app.lock().unwrap().list::<Item>("item").unwrap().iter().any(|item|item.turn_id==turn.turn_id) {
                                drop(run);
                                return Err(Interrupted.into())
                            }
                        }
                    }
                } else {
                    run.await
                }
            }).await.unwrap();
            drop(peer.input);
            assert!(
                timeout(Duration::from_secs(3), child.wait())
                    .await
                    .unwrap()
                    .unwrap()
                    .success()
            );
            let history = app.lock().unwrap().list::<Item>("item").unwrap();
            let messages = history
                .iter()
                .filter(|i| i.turn_id == turn.turn_id)
                .map(|item| item.text.as_str())
                .collect::<Vec<_>>();
            match case {
                "start" | "resume" => {
                    result.unwrap();
                    assert_eq!(messages, ["hello world"]);
                }
                "cancel" | "interrupt" => {
                    assert!(result.unwrap_err().is::<Interrupted>());
                    assert_eq!(
                        messages,
                        [if case == "cancel" {
                            "hello"
                        } else {
                            "hello world"
                        }]
                    );
                }
                _ => {
                    assert_eq!(
                        result.unwrap_err().to_string(),
                        match case {
                            "logged-out" | "api-key" => "reauth_required",
                            "unlisted" => "model_unavailable",
                            _ => "sandbox_unavailable",
                        },
                        "{case}"
                    );
                    assert!(messages.is_empty());
                }
            }
        }
        fs::write(home.join(".codex/hooks.json"), "{}").unwrap();
        assert!(restricted(&exe, &home, &cwd, false, &login).is_err());
    }
}
