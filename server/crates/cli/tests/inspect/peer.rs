//! A stand-alone scripted CLI with no dependencies or real sign-in.
use std::{env, io, time::Duration};
fn main() {
    assert!(env::var_os("OPENAI_API_KEY").is_none());
    assert!(env::var_os("ANTHROPIC_API_KEY").is_none());
    assert!(env::var_os("SHOULD_NOT_INHERIT").is_none());
    eprintln!("forbidden-marker");
    let args: Vec<_> = env::args().skip(1).collect();
    let mode = env::args().next().unwrap();
    if args.ends_with(&["--version".into()]) {
        if mode.ends_with("-slow") {
            std::thread::sleep(Duration::from_secs(30));
        }
        if mode.ends_with("-huge") {
            print!("{}", "x".repeat(150_000));
        }
        if mode.ends_with("-v1") {
            println!("1.19.6");
            return;
        }
        if mode.ends_with("-v2") {
            println!("opencode 2.6.1");
            return;
        }
        if args.len() > 1 {
            assert_eq!(args, ["--restricted", "--strict-mcp-config", "--version"]);
            println!("2.1.88 (Claude Code) forbidden-marker");
        } else {
            println!("codex-cli 0.123.4 forbidden-marker");
        }
        return;
    }
    if args.ends_with(&["--help".into()]) {
        assert_eq!(args, ["--restricted", "--strict-mcp-config", "--help"]);
        println!(
            "  --effort <level> Choices: low, medium,\n                   high, forbidden-marker"
        );
        println!(
            "  --model <model> alias 'opus' or 'sonnet' or claude-haiku-4.5 or forbidden-marker"
        );
        return;
    }
    if args.starts_with(&[
        "--restricted".into(),
        "--strict-mcp-config".into(),
        "--setting-sources".into(),
        String::new(),
    ]) {
        linux_claude(&args);
        return;
    }
    if args.ends_with(&["auth".into(), "status".into(), "--json".into()]) {
        assert_eq!(
            args,
            [
                "--restricted",
                "--strict-mcp-config",
                "auth",
                "status",
                "--json"
            ]
        );
        println!(
            "{}",
            r#"{"loggedIn":true,"authMethod":"claude.ai","email":"forbidden-marker@example.com","orgName":"forbidden-marker"}"#
        );
        return;
    }
    assert!(args.iter().any(|s| s == "app-server"));
    let mut id = 0;
    for line in io::stdin().lines() {
        let line = line.unwrap();
        if line.contains(r#""method":"initialized""#) {
            continue;
        }
        id += 1;
        assert!(line.contains(&format!("\"id\":{}", id)));
        let method = |name: &str| line.contains(&format!("\"method\":\"{}\"", name));
        if mode.ends_with("-optional")
            && (method("account/rateLimits/read") || method("account/usage/read"))
        {
            println!(
                "{{\"id\":{},\"error\":{{\"code\":-32601,\"message\":\"forbidden-marker\"}}}}",
                id
            );
            continue;
        }
        let result = if method("initialize") {
            r#"{}"#
        } else if method("config/read") {
            r#"{"config":{"cli_auth_credentials_store":"file","sandbox_mode":"read-only","approval_policy":"never","web_search":"disabled","model_provider":"openai","features":{"hooks":false,"shell_tool":false,"unified_exec":false,"view_image":false,"apps":false,"plugins":false,"multi_agent":false,"code_mode":false,"js_repl":false,"memories":false,"image_generation":false,"browser_use":false,"computer_use":false}}}"#
        } else if method("account/read") {
            assert!(line.contains(r#""refreshToken":false"#));
            println!(
                "{}",
                r#"{"method":"account/updated","params":{"email":"forbidden-marker"}}"#
            );
            r#"{"account":{"type":"chatgpt","email":"forbidden-marker@example.com"},"requiresOpenaiAuth":true}"#
        } else if method("model/list") {
            if mode.ends_with("-callback") {
                println!("{}", r#"{"id":42,"method":"forbidden-marker","params":{}}"#);
            }
            if mode.ends_with("-oversized") {
                println!(
                    "{{\"method\":\"notice\",\"params\":\"{}\"}}",
                    "x".repeat(2 * 1024 * 1024)
                );
            }
            assert!(line.contains(r#""includeHidden":false"#));
            assert!(line.contains(r#""modelProvider":"openai""#));
            if line.contains(r#""cursor":"second""#) {
                r#"{"data":[{"model":"o3","isDefault":false,"hidden":false,"inputModalities":["text"]},{"model":"gpt-ignored","hidden":true,"inputModalities":["text"]},{"model":"gpt-image-only","hidden":false,"inputModalities":["image"]},{"id":"gpt-id-only","hidden":false,"inputModalities":["text"]}]}"#
            } else {
                r#"{"data":[{"model":"gpt-5","hidden":false,"inputModalities":["image","text","unknown"],"id":"forbidden-marker","displayName":"forbidden-marker","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high","description":"forbidden-marker"},{"reasoningEffort":"forbidden-marker"}],"defaultReasoningEffort":"high"},{"model":"forbidden-marker@example.com"}],"nextCursor":"second"}"#
            }
        } else if method("account/rateLimits/read") {
            assert!(!line.contains("params"));
            r#"{"rateLimits":{"primary":{"usedPercent":12.5,"windowDurationMins":300,"resetsAt":2000000000},"secondary":{"usedPercent":25},"credits":{"balance":"forbidden-marker"}}}"#
        } else if method("account/usage/read") {
            assert!(!line.contains("params"));
            r#"{"summary":{"lifetimeTokens":123,"peakDailyTokens":98,"untrusted":"forbidden-marker"}}"#
        } else {
            panic!("unexpected method");
        };
        println!("{{\"id\":{},\"result\":{}}}", id, result);
    }
}

// A synthetic private directory models an atomic provider refresh.
fn linux_claude(args: &[String]) {
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};
    let location = PathBuf::from(env::var_os("CLAUDE_CONFIG_DIR").unwrap());
    assert_eq!(location, PathBuf::from("/run/lil-code-claude"));
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    assert!(!home.join(".claude").exists());
    assert!(!home.join(".codex/auth.json").exists());
    assert_eq!(env::current_dir().unwrap().read_dir().unwrap().count(), 0);
    assert!(fs::write("checkout-write", "blocked").is_err());
    let marker = location.join("test-only");
    assert_eq!(fs::read(&marker).unwrap(), b"isolated");
    assert!(!location.join("ordinary-home").exists());
    if args.ends_with(&["auth".into(), "status".into(), "--json".into()]) {
        let replacement = location.join("replace");
        fs::write(&replacement, b"test-only").unwrap();
        fs::set_permissions(&replacement, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(&replacement, location.join(".credentials.json")).unwrap();
        println!(
            "{}",
            r#"{"loggedIn":true,"authMethod":"claude.ai","email":"forbidden-marker@example.com"}"#
        );
        return;
    }
    assert!(
        args.windows(2)
            .any(|pair| pair[0] == "--tools" && pair[1].is_empty())
    );
    let mut prompt = String::new();
    io::stdin().read_line(&mut prompt).unwrap();
    let session = args
        .windows(2)
        .find(|pair| pair[0] == "--session-id")
        .map(|pair| pair[1].as_str());
    assert!(prompt.contains(&format!(r#""session_id":"{}""#, session.unwrap_or(""))));
    let session = session.unwrap_or("test");
    println!(
        r#"{{"type":"system","subtype":"init","tools":[],"mcp_servers":[],"permissionMode":"dontAsk","session_id":"{session}"}}"#
    );
    println!(
        r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"test-answer"}}]}},"session_id":"{session}"}}"#
    );
    println!(
        r#"{{"type":"result","subtype":"success","is_error":false,"result":"test-answer","stop_reason":"end_turn","permission_denials":[],"session_id":"{session}"}}"#
    );
}
