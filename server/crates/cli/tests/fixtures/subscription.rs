//! Deterministic stand-in for a signed-in CLI. Build with rustc (no crates).
//! No network, checkout access, reading of credentials or process execution.
use std::{env, io};

#[path = "subscription/claude.rs"]
mod claude;
#[path = "subscription/codex.rs"]
mod codex;

fn next() -> String {
    let mut line = String::new();
    if io::stdin().read_line(&mut line).unwrap() == 0 {
        std::process::exit(0);
    }
    line
}

fn main() {
    for name in ["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "LIL_CODE_TOKEN"] {
        assert!(env::var_os(name).is_none());
    }
    assert!(
        env::current_dir()
            .unwrap()
            .read_dir()
            .unwrap()
            .next()
            .is_none()
    );
    let args: Vec<_> = env::args().skip(1).collect();
    if args[0] == "--restricted" {
        return claude::run(&args);
    }
    assert_eq!(args[0], "app-server");
    codex::run();
}

fn scenario(
    prompt: &str,
    in_context: bool,
    mut call: impl FnMut(u8, &str, &str, bool) -> String,
) -> &'static str {
    let current = prompt.rsplit("Current request:").next().unwrap();
    if in_context {
        assert!(!prompt.contains("Earlier conversation"));
    }
    if current.contains("text only") {
        assert!(prompt.contains("FIXTURE_DONE") && prompt.contains("FOLLOW_OK"));
        assert!(!prompt.contains("Test command") && !prompt.contains("node --test"));
        return "TEXT_ONLY_OK";
    }
    if current.contains("follow up") {
        assert_eq!(prompt.contains("FIXTURE_DONE"), !in_context);
        assert!(call(1, "read_file", r#"{"path":"demo.txt"}"#, true).contains("fixed"));
        return "FOLLOW_OK";
    }
    if current.contains("interrupt a test") {
        call(
            1,
            "run_command",
            r#"{"command":"node --test demo.test.mjs"}"#,
            true,
        );
        panic!("an interrupted test should not return")
    }
    if current.contains("pending") {
        call(
            1,
            "create_file",
            r#"{"path":"pending.txt","text":"unwanted"}"#,
            true,
        );
        panic!("cancelled or revoked tool should not return")
    }
    assert!(call(5, "list_files", r#"{"path":""}"#, true).contains("demo.txt"));
    assert!(call(6, "search_files", r#"{"query":"initial"}"#, true).contains("demo.txt"));
    let read = call(1, "read_file", r#"{"path":"demo.txt"}"#, true);
    assert!(read.contains("initial"));
    let version = read
        .split(r#"\"version\":\""#)
        .nth(1)
        .unwrap()
        .split('\\')
        .next()
        .unwrap();
    assert!(!version.is_empty() && version.bytes().all(|b| b.is_ascii_hexdigit()));
    call(
        2,
        "create_file",
        r#"{"path":"denied.txt","text":"do not save"}"#,
        false,
    );
    let args = format!(r#"{{"path":"demo.txt","version":"{version}","text":"fixed\n"}}"#);
    call(3, "write_file", &args, true);
    let command = r#"{"command":"node --test demo.test.mjs"}"#;
    assert!(call(4, "run_command", command, true).contains("the approved change is visible"));
    "FIXTURE_DONE"
}
