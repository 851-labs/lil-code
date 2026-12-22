//! Offline stdio peers for the folderless benchmark. No files, sockets or tools.
//! A nonce names both the conversation and the turn, even across provider restarts.
#![forbid(unsafe_code)]

mod claude;
mod codex;
mod opencode;

use serde_json::Value;
use std::{env, io::BufRead, process};

const KEY: &str = "local-synthetic-test-key";

fn send(frame: Value) {
    println!("{frame}");
}

fn frames() -> impl Iterator<Item = Value> {
    std::io::stdin()
        .lock()
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
}

#[derive(Default)]
struct Chat {
    last: Option<u64>,
    resumed: bool,
}

struct Answer {
    id: String,
    text: String,
    hold: bool,
}

fn nonce(tag: &str) -> u64 {
    assert!(tag.len() == 16 && tag.bytes().all(|b| b.is_ascii_hexdigit()));
    u64::from_str_radix(tag, 16).unwrap()
}

impl Chat {
    fn answer(&mut self, prompt: &Value) -> Answer {
        let text = prompt.as_str().unwrap();
        let (history, request) = match text.split_once("\n\nCurrent request:\n") {
            Some((prefix, request)) => {
                let json = prefix
                    .strip_prefix("Earlier conversation (JSON):\n")
                    .unwrap();
                (Some(serde_json::from_str::<Value>(json).unwrap()), request)
            }
            None => (None, text),
        };
        let (action, id) = request.split_once('-').unwrap();
        let current = nonce(id);
        if let Some(last) = self.last {
            assert!(history.is_none() && last >> 32 == current >> 32 && last < current);
        } else if !self.resumed && current as u32 != 1 {
            // The first turn always completes. Stopped and crashed turns leave gaps.
            assert!(history.is_some());
        }
        if let Some(history) = history {
            let turns = history["turns"].as_array().unwrap();
            assert!(!turns.is_empty() && turns.len() <= 32);
            let mut previous = 0;
            for pair in turns {
                let tag = pair[0]["text"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("bench-")
                    .unwrap();
                let n = nonce(tag);
                assert!(previous < n && n < current && n >> 32 == current >> 32);
                assert!(pair[0]["role"] == "user" && pair[1]["role"] == "assistant");
                assert!(
                    pair[1]["text"] == format!("reply-{tag}")
                        && pair.as_array().unwrap().len() == 2
                );
                previous = n;
            }
        }
        self.last = Some(current);
        let prefix = match action {
            "bench" => "reply",
            "hold" => "holding",
            "crash" => process::exit(42),
            _ => panic!("unexpected benchmark action"),
        };
        Answer {
            id: id.into(),
            text: format!("{prefix}-{id}"),
            hold: action == "hold",
        }
    }
}

fn main() {
    // Even rejected inputs and credentials must never be logged.
    std::panic::set_hook(Box::new(|_| {}));
    let args: Vec<_> = env::args().skip(1).collect();
    if args == ["--bench-fixture"] {
        return println!("lil-code-bench-peer-v1");
    }
    for key in [
        "LIL_CODE_TOKEN",
        "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CODEX_API_KEY",
    ] {
        assert!(env::var_os(key).is_none());
    }
    if args == ["acp"] {
        assert!(env::var("OPENAI_API_KEY").as_deref() == Ok(KEY));
        return opencode::run();
    }
    assert!(env::var_os("OPENAI_API_KEY").is_none());
    match args[0].as_str() {
        "--version" => println!("2.0.0-benchmark"),
        "app-server" => codex::run(&args),
        "--restricted" => claude::run(&args),
        _ => panic!("unexpected peer arguments"),
    }
}

// Linux PID namespaces can assign the same PID to separate workers. Include
// the sandbox home in the ID without exposing its path or writing a marker.
fn session_id(index: usize) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    env::var_os("HOME").hash(&mut hasher);
    format!("bench-{:x}-{}-{index}", hasher.finish(), process::id())
}
