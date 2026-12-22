//! Linux timing control for installed.py's folderless /bench-driver only.
#![forbid(unsafe_code)]

use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, Read, Write},
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::Path,
    process::{Command, ExitCode, Stdio},
    time::{Duration, Instant},
};

const PROGRAM: &str = "/usr/libexec/lil-code-fixture";
const SAMPLE: &str = "local-only-synthetic-credential";
const URL: &str = "http://127.0.0.1:18183/v1";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn require(valid: bool) -> Result<()> {
    valid
        .then_some(())
        .ok_or_else(|| "invalid benchmark fixture".into())
}

fn isolated() -> Result<()> {
    require(cfg!(target_os = "linux"))?;
    let status = fs::read_to_string("/proc/self/status")?;
    let uid = status
        .lines()
        .find_map(|s| s.strip_prefix("Uid:"))
        .and_then(|s| s.split_whitespace().nth(1))
        .ok_or("euid")?;
    require(uid.parse::<u32>()? != 0)?;
    let devices = fs::read_to_string("/proc/net/dev")?;
    let names = devices
        .lines()
        .skip(2)
        .map(|s| s.split_once(':').map(|(name, _)| name.trim()));
    require(names.eq([Some("lo")]))
}

fn mark_launch() -> Result<()> {
    require(!Path::new("/work").try_exists()? && fs::read_dir(".")?.next().is_none())?;
    let home = fs::canonicalize(env::var_os("HOME").ok_or("home")?)?;
    let root = Path::new("/tmp/profile/workers");
    require(home.starts_with(root) && home != root)?;
    let mut nonce = [0; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut nonce)?;
    let name = format!(".bench-launch-{:032x}", u128::from_le_bytes(nonce));
    fs::DirBuilder::new().mode(0o700).create(home.join(name))?;
    Ok(())
}

fn opencode(cli: &mut Command) -> Result<()> {
    require(env::var("OPENAI_API_KEY")? == SAMPLE)?;
    let mut config: Value = serde_json::from_str(&env::var("OPENCODE_CONFIG_CONTENT")?)?;
    let rules = config["permissions"].as_array().ok_or("permissions")?;
    require(rules.iter().all(|rule| rule["effect"] == "deny"))?;
    for action in ["*", "read", "glob", "grep", "shell", "edit"] {
        require(
            rules
                .iter()
                .any(|r| r["action"] == action && r["resource"] == "*"),
        )?;
    }
    config["providers"] = json!({"openai":{"settings":{"baseURL":URL}}});
    cli.env("OPENCODE_CONFIG_CONTENT", config.to_string());
    Err(cli.exec().into())
}

fn forward(mut pipe: impl Write) -> Result<()> {
    let mut signed_in = false;
    for line in io::stdin().lock().lines() {
        let mut frame: Value = serde_json::from_str(&line?)?;
        match frame["method"].as_str() {
            Some("account/login/start") => {
                let p = &frame["params"];
                require(p["type"] == "apiKey" && p["apiKey"] == SAMPLE)?;
                signed_in = true;
            }
            Some("thread/start" | "thread/resume") => {
                let p = &mut frame["params"];
                require(signed_in && p["sandbox"] == "read-only" && p["dynamicTools"].is_null())?;
                require(p["config"].is_null() || p["config"].is_object())?;
                p["config"]["openai_base_url"] = json!(URL);
            }
            _ => {}
        }
        let mut data = serde_json::to_vec(&frame)?;
        data.push(b'\n');
        pipe.write_all(&data)?;
        pipe.flush()?;
    }
    Ok(())
}

fn run() -> Result<()> {
    isolated()?;
    let argv: Vec<_> = env::args().collect();
    require(argv[0] == "/bench-driver")?;
    let args = &argv[1..];
    if args == ["bench-imports", "codex"] || args == ["bench-imports", "opencode"] {
        return Ok(());
    }
    require(args == ["acp"] || args.first().is_some_and(|arg| arg == "app-server"))?;
    for key in [
        "LIL_CODE_TOKEN",
        "CODEX_API_KEY",
        "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_OAUTH_TOKEN",
    ] {
        require(env::var_os(key).is_none())?;
    }
    mark_launch()?;
    let mut cli = Command::new(PROGRAM);
    cli.args(args).stderr(Stdio::null());
    if args == ["acp"] {
        return opencode(&mut cli);
    }
    require(env::var_os("OPENAI_API_KEY").is_none())?;
    let mut child = cli.stdin(Stdio::piped()).spawn()?;
    if forward(child.stdin.take().ok_or("stdin")?).is_ok() {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                return require(status.success());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let _ = child.kill();
    child.wait()?;
    Err("Codex replay failed".into())
}

fn main() -> ExitCode {
    // Never print arguments, credentials, paths, frames or parser diagnostics.
    std::panic::set_hook(Box::new(|_| {}));
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
