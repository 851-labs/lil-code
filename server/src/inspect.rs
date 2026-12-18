//! One-shot owner diagnostics. No keys, prompts, provider identifiers or
//! untrusted free text cross the probe boundary.
use std::{
    fs::Permissions,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, ensure};
use lil_code_protocol::{
    AgentInspection, AgentLimit, AgentModel, AgentUsage, InspectAgent, InspectionStatus as Status,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Semaphore,
    time::timeout,
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::{
    Providers, accounts,
    db::Db,
    error::{Error, Result},
    sandbox,
    worker::{claude, native_codex},
};

const METADATA_TIMEOUT: Duration = Duration::from_secs(3);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_TEXT: u64 = 128 * 1024;
static SLOTS: Semaphore = Semaphore::const_new(4);

pub(crate) fn inspect_agent(
    app: &std::sync::Arc<crate::App>,
    grant: &lil_code_protocol::Grant,
    req: InspectAgent,
    _: Option<blake3::Hash>,
) -> Result<AgentInspection> {
    if grant.client_id != "owner" {
        return Err(Error::forbidden());
    }
    let probe = {
        let db = app.lock()?;
        Probe::prepare(&db, &app.providers, req)?
    };
    tokio::runtime::Handle::current().block_on(probe.run(&app.shutdown))
}

struct Probe {
    agent: String,
    executable: Option<PathBuf>,
    status: Status,
}

impl Probe {
    /// Snapshot permission and configuration only. Never fetch a key.
    pub(crate) fn prepare(db: &Db, providers: &Providers, req: InspectAgent) -> Result<Self> {
        let agent = req.agent;
        let executable = match agent.as_str() {
            "fake" => None,
            "codex" => providers.codex.clone(),
            "claude" => providers.claude.clone(),
            "opencode" => providers.opencode.clone(),
            _ => return Err(Error::invalid("Unknown agent")),
        };
        let status = if let Some(id) = req.account_id {
            let mismatch =
                || Error::conflict("account_mismatch", "Account belongs to another agent");
            if accounts::agent(db, &id)? != agent {
                return Err(mismatch());
            }
            let key_agent = accounts::key_agent(db, &id)?;
            let bound = accounts::native_bound(db, &id, &agent)?;
            if key_agent.as_ref().is_some_and(|a| *a != agent) {
                return Err(mismatch());
            }
            if bound && key_agent.is_some() {
                Status::CredentialConflict
            } else if !providers.network {
                Status::NetworkDisabled
            } else if key_agent.is_some() {
                Status::KeyConfigured
            } else if matches!(agent.as_str(), "codex" | "claude") && bound {
                Status::Ready
            } else {
                Status::ReauthenticationRequired
            }
        } else {
            Status::AccountRequired
        };
        Ok(Self {
            agent,
            executable,
            status,
        })
    }

    pub(crate) async fn run(self, shutdown: &CancellationToken) -> Result<AgentInspection> {
        let mut result = AgentInspection {
            agent: self.agent,
            path: None,
            version: None,
            available: false,
            ready: false,
            status: Status::NotConfigured,
            models: vec![],
            cli_reasoning_efforts: vec![],
            limits: vec![],
            usage: None,
        };
        if result.agent == "fake" {
            result.status = Status::Ready;
            result.available = true;
            result.ready = true;
            return Ok(result);
        }
        let Some(path) = self.executable else {
            return Ok(result);
        };
        let _permit = SLOTS
            .try_acquire()
            .map_err(|_| Error::conflict("busy", "Diagnostics are busy"))?;
        result.status = tokio::select! {
            _ = shutdown.cancelled() => return Err(Error::conflict("stopping", "Server is stopping")),
            status = inspect(&path, self.status, &mut result) => status,
        };
        result.ready = result.status == Status::Ready;
        Ok(result)
    }
}

async fn inspect(path: &Path, status: Status, out: &mut AgentInspection) -> Status {
    let display = std::env::home_dir()
        .and_then(|home| path.strip_prefix(home).ok())
        .map_or_else(|| path.to_owned(), |tail| Path::new("~").join(tail));
    out.path = display
        .to_str()
        .filter(|s| !s.contains(char::is_control))
        .map(str::to_owned);
    if !path.is_absolute()
        || !path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    {
        return Status::InvalidExecutable;
    }
    let version_args: &[&str] = if out.agent == "claude" {
        &["--restricted", "--strict-mcp-config", "--version"]
    } else {
        &["--version"]
    };
    let version = match timeout(METADATA_TIMEOUT, text(path, version_args, false)).await {
        Ok(Ok(bytes)) => parse_version(&bytes),
        Ok(Err(_)) => None,
        Err(_) => return Status::TimedOut,
    };
    if version.is_none() {
        return Status::ProbeFailed;
    }
    out.available = true;
    out.version = version;

    if out.agent == "claude"
        && let Ok(Ok(help)) = timeout(
            METADATA_TIMEOUT,
            text(
                path,
                &["--restricted", "--strict-mcp-config", "--help"],
                false,
            ),
        )
        .await
    {
        claude_help(&String::from_utf8_lossy(&help), out);
    }
    if out.agent == "claude" && !claude::NATIVE_LOGIN_SUPPORTED {
        out.available = false;
        return Status::UnsupportedPlatform;
    }
    // Versions and CLI help never require access to the native login.
    if status != Status::Ready {
        return status;
    }
    let login = async {
        if out.agent == "claude" {
            let bytes = text(path, &[], true).await?;
            let data: Value = serde_json::from_slice(&bytes)?;
            claude_login(&data)
        } else {
            codex_login(path, out).await
        }
    };
    match timeout(LOGIN_TIMEOUT, login).await {
        Ok(Ok(true)) => Status::Ready,
        Ok(Ok(false)) => Status::ReauthenticationRequired,
        // Native launchers refuse an absent or unsafe login before spawning.
        Ok(Err(e)) if e.to_string() == "reauth_required" => Status::ReauthenticationRequired,
        Ok(Err(e)) if e.to_string().contains("signed native Claude") => Status::InvalidExecutable,
        Ok(Err(_)) => Status::ProbeFailed,
        Err(_) => Status::TimedOut,
    }
}

/// Fresh directories for each process. Even metadata commands cannot leave
/// settings or plugins where the authenticated command would pick them up.
struct Session {
    child: Child,
    #[cfg(target_os = "macos")]
    _group: crate::worker::Group,
    _home: tempfile::TempDir,
    _cwd: tempfile::TempDir,
    cwd: PathBuf,
}

impl Session {
    fn spawn(
        interactive: bool,
        build: impl FnOnce(&Path, &Path) -> anyhow::Result<Command>,
    ) -> anyhow::Result<Self> {
        let private = || {
            tempfile::Builder::new()
                .permissions(Permissions::from_mode(0o700))
                .tempdir()
        };
        let home = private()?;
        let cwd = private()?;
        let path = cwd.path().canonicalize()?;
        let mut cmd = build(&home.path().canonicalize()?, &path)?;
        #[cfg(target_os = "macos")]
        cmd.process_group(0);
        let child = cmd
            .kill_on_drop(true)
            .stdin(if interactive {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        #[cfg(target_os = "macos")]
        let group = crate::worker::Group::watch(child.id().context("No process")?)?;
        Ok(Self {
            child,
            #[cfg(target_os = "macos")]
            _group: group,
            _home: home,
            _cwd: cwd,
            cwd: path,
        })
    }
}

async fn text(path: &Path, args: &[&str], login: bool) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    let mut session = Session::spawn(false, |home, cwd| {
        if login {
            claude::status_command(path, home, cwd, true)
        } else {
            sandbox::command(path, args, cwd, home, false, false)
        }
    })?;
    let mut bytes = Zeroizing::new(Vec::new());
    session
        .child
        .stdout
        .take()
        .context("Missing output")?
        .take(MAX_TEXT + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes.len() as u64 <= MAX_TEXT);
    let status = session.child.wait().await?;
    // A signed-out Claude CLI can exit 1 with a structured loggedIn:false.
    ensure!(
        status.success()
            || (login
                && status.code() == Some(1)
                && serde_json::from_slice::<Value>(&bytes)?["loggedIn"] == false)
    );
    Ok(bytes)
}

fn parse_version(bytes: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(bytes).ok()?.lines().next()?;
    let mut words = line.split_ascii_whitespace();
    let first = words.next()?;
    let version = match first {
        "codex-cli" | "opencode" | "claude" => words.next()?,
        token => token,
    }
    .trim_start_matches('v')
    .split(['-', '+'])
    .next()?;
    let mut parts = version.split('.');
    for _ in 0..3 {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 6 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    parts.next().is_none().then(|| version.into())
}

fn claude_login(data: &Value) -> anyhow::Result<bool> {
    let logged_in = data["loggedIn"]
        .as_bool()
        .context("Missing authentication status")?;
    // API keys, external OAuth tokens and helpers are not native Claude.ai sessions.
    Ok(logged_in && data["authMethod"] == "claude.ai")
}

fn claude_help(help: &str, out: &mut AgentInspection) {
    let mut flag = "";
    for line in help.lines() {
        let options = line.trim_start();
        if options.starts_with('-') || !line.starts_with(char::is_whitespace) {
            flag = options.split_ascii_whitespace().next().unwrap_or_default();
        }
        if !matches!(flag, "--model" | "--effort") {
            continue;
        }
        let tokens: Vec<_> = options
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .collect();
        if flag == "--model" {
            for alias in ["sonnet", "opus", "haiku", "opusplan"] {
                if tokens.contains(&alias) && !out.models.iter().any(|m| m.id == alias) {
                    out.models.push(AgentModel {
                        id: alias.into(),
                        input_modalities: vec![],
                        default: None,
                        reasoning_efforts: vec![],
                        default_reasoning_effort: None,
                    });
                }
            }
        }
        if flag == "--effort" {
            for level in ["low", "medium", "high", "xhigh", "max"] {
                if tokens.contains(&level) && !out.cli_reasoning_efforts.iter().any(|e| e == level)
                {
                    out.cli_reasoning_efforts.push(level.into());
                }
            }
        }
    }
}

/// Short, sequential JSON-RPC exchange. Bound total bytes, page count and
/// elapsed time, including unsolicited notifications. No server requests,
/// tool dispatch, login, refresh, thread or turn operations.
struct Codex {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    remaining: u64,
    id: u32,
}

impl Codex {
    async fn send(&mut self, value: Value) -> anyhow::Result<()> {
        let mut frame = serde_json::to_vec(&value)?;
        frame.push(b'\n');
        self.input.write_all(&frame).await?;
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Value) -> anyhow::Result<Value> {
        self.id += 1;
        let mut message = json!({"id":self.id,"method":method});
        if !params.is_null() {
            message["params"] = params;
        }
        self.send(message).await?;
        loop {
            let mut bytes = Zeroizing::new(Vec::new());
            let n = (&mut self.output)
                .take(self.remaining)
                .read_until(b'\n', &mut bytes)
                .await?;
            ensure!(bytes.last() == Some(&b'\n'));
            self.remaining -= n as u64;
            let mut msg: Value = serde_json::from_slice(&bytes)?;
            if msg.get("method").is_some() {
                ensure!(msg.get("id").is_none());
                continue;
            }
            ensure!(
                msg["id"] == self.id && msg.get("error").is_none() && msg["result"].is_object()
            );
            return Ok(msg["result"].take());
        }
    }
}

async fn codex_login(path: &Path, out: &mut AgentInspection) -> anyhow::Result<bool> {
    let mut session = Session::spawn(true, |home, cwd| {
        native_codex::command(path, home, cwd, true)
    })?;
    let mut rpc = Codex {
        input: session.child.stdin.take().context("Missing input")?,
        output: BufReader::new(session.child.stdout.take().context("Missing output")?),
        remaining: 2 * 1024 * 1024,
        id: 0,
    };
    rpc.request(
        "initialize",
        json!({
            "clientInfo":{"name":"lil_code","title":"Lil Code","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
        }),
    )
    .await?;
    rpc.send(json!({"method":"initialized","params":{}}))
        .await?;
    let config = rpc
        .request("config/read", json!({"cwd":session.cwd}))
        .await?;
    ensure!(native_codex::native_configuration_valid(&config));
    let login = rpc
        .request("account/read", json!({"refreshToken":false}))
        .await?;
    if login["account"]["type"] != "chatgpt" || login["requiresOpenaiAuth"] != true {
        return Ok(false);
    }
    let mut params = json!({"modelProvider":"openai","includeHidden":false,"limit":100});
    for _ in 0..5 {
        let mut page = rpc.request("model/list", params.clone()).await?;
        let entries = page["data"].as_array().context("Missing model list")?;
        ensure!(entries.len() <= 100);
        for model in entries.iter().filter_map(codex_model) {
            if !out.models.iter().any(|m| m.id == model.id) {
                out.models.push(model);
            }
        }
        if page["nextCursor"].is_null() {
            break;
        }
        ensure!(
            page["nextCursor"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && s.len() <= 4096)
        );
        params["cursor"] = page["nextCursor"].take();
    }
    // Older versions or some accounts may not expose quotas or token usage.
    // A failed optional call does not invalidate a verified login.
    let _ = timeout(Duration::from_secs(2), async {
        if let Ok(data) = rpc.request("account/rateLimits/read", Value::Null).await {
            out.limits = codex_limits(&data);
        }
        if let Ok(data) = rpc.request("account/usage/read", Value::Null).await {
            out.usage = codex_usage(&data);
        }
    })
    .await;
    Ok(true)
}

fn codex_model(entry: &Value) -> Option<AgentModel> {
    let id = native_codex::text_model(entry)?;
    if id.len() > 96
        || !(id.starts_with("gpt-")
            || id.starts_with("codex-")
            || id.starts_with('o') && id.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
        || !id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        })
    {
        return None;
    }
    let mut efforts: Vec<String> = vec![];
    if let Some(options) = entry["supportedReasoningEfforts"].as_array() {
        for option in options {
            if let Some(level @ ("none" | "minimal" | "low" | "medium" | "high" | "xhigh")) =
                option["reasoningEffort"].as_str()
                && !efforts.iter().any(|e| e == level)
            {
                efforts.push(level.into());
            }
        }
    }
    Some(AgentModel {
        id: id.into(),
        input_modalities: ["text", "image"]
            .into_iter()
            .filter(|kind| {
                entry["inputModalities"]
                    .as_array()
                    .is_some_and(|values| values.iter().any(|v| v == *kind))
            })
            .map(str::to_owned)
            .collect(),
        default: entry["isDefault"].as_bool(),
        default_reasoning_effort: efforts
            .iter()
            .find(|e| entry["defaultReasoningEffort"] == **e)
            .cloned(),
        reasoning_efforts: efforts,
    })
}

fn codex_limits(data: &Value) -> Vec<AgentLimit> {
    let limits = if data["rateLimitsByLimitId"]["codex"].is_object() {
        &data["rateLimitsByLimitId"]["codex"]
    } else {
        &data["rateLimits"]
    };
    ["primary", "secondary"]
        .into_iter()
        .filter_map(|window| {
            let value = &limits[window];
            let used = value["usedPercent"].as_f64()?;
            (0.0..=100.0).contains(&used).then(|| AgentLimit {
                window: window.into(),
                used_percent: used,
                window_duration_mins: value["windowDurationMins"].as_u64().filter(|m| *m > 0),
                resets_at: value["resetsAt"].as_u64(),
            })
        })
        .collect()
}

fn codex_usage(data: &Value) -> Option<AgentUsage> {
    let lifetime_tokens = data["summary"]["lifetimeTokens"].as_u64();
    let peak_daily_tokens = data["summary"]["peakDailyTokens"].as_u64();
    (lifetime_tokens.is_some() || peak_daily_tokens.is_some()).then_some(AgentUsage {
        lifetime_tokens,
        peak_daily_tokens,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_native_claude_logins_are_ready() {
        assert!(claude_login(&json!({"loggedIn":true,"authMethod":"claude.ai"})).unwrap());
        for data in [
            json!({"loggedIn":false,"authMethod":"none"}),
            json!({"loggedIn":true}),
            json!({"loggedIn":true,"authMethod":"api_key"}),
            json!({"loggedIn":true,"authMethod":"oauth_token"}),
            json!({"loggedIn":true,"authMethod":"third_party"}),
        ] {
            assert!(!claude_login(&data).unwrap());
        }
        assert!(claude_login(&json!({"loggedIn":"true"})).is_err());
    }

    #[test]
    fn versions_models_and_defaults_are_sanitized() {
        assert_eq!(
            parse_version(b"codex-cli 0.123.4+custom\nextra").as_deref(),
            Some("0.123.4")
        );
        assert_eq!(parse_version(b"v1.2.3").as_deref(), Some("1.2.3"));
        assert!(parse_version(b"error: synthetic@example.invalid").is_none());
        for model in [
            json!({"model":"gpt-5","hidden":"false","inputModalities":["text"]}),
            json!({"model":"gpt-5","inputModalities":["text"]}),
            json!({"model":"gpt-5","hidden":false,"inputModalities":["image"]}),
            json!({"model":"gpt-5","hidden":false}),
            json!({"id":"gpt-5","hidden":false,"inputModalities":["text"]}),
            json!({"model":"gpt-5@example.invalid","hidden":false,"inputModalities":["text"]}),
            json!({"model":"gpt-user/path","hidden":false,"inputModalities":["text"]}),
            json!({"model":"sk-synthetic","hidden":false,"inputModalities":["text"]}),
        ] {
            assert!(codex_model(&model).is_none());
        }
        let model = codex_model(&json!({
            "model":"gpt-5.2-codex", "hidden":false, "inputModalities":["text"],
            "defaultReasoningEffort":"max",
            "supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"high"}]
        }))
        .unwrap();
        assert_eq!(model.reasoning_efforts, ["high"]);
        assert!(model.default_reasoning_effort.is_none());
    }

    #[test]
    fn missing_usage_stays_unknown_and_only_codex_windows_are_reported() {
        assert!(
            codex_usage(&json!({"summary":{"lifetimeTokens":null,"peakDailyTokens":-1}})).is_none()
        );
        let usage = codex_usage(&json!({"summary":{"peakDailyTokens":0}})).unwrap();
        assert_eq!(usage.peak_daily_tokens, Some(0));
        assert!(usage.lifetime_tokens.is_none());
        let limits = codex_limits(&json!({
            "rateLimits":{"primary":{"usedPercent":40}},
            "rateLimitsByLimitId":{
                "codex":{"primary":{"usedPercent":12,"windowDurationMins":0,"resetsAt":-1},
                        "secondary":{"usedPercent":107}},
                "another":{"primary":{"usedPercent":99}}
            }
        }));
        assert_eq!(
            serde_json::to_value(limits).unwrap(),
            json!([{"window":"primary","usedPercent":12.0}])
        );
    }
}
