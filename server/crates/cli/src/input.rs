//! A launcher can pipe private input. If stdin is a terminal, use the same
//! descriptor for a hidden line and leave stdout free for the JSON response.

use anyhow::Result;
use rustix::termios::{self, OptionalActions};
use std::io::{self, IsTerminal, Read};
use zeroize::Zeroizing;

pub(crate) fn hidden_line(prompt: &str) -> Result<Zeroizing<String>> {
    // rpassword needs a terminal fd to disable echo and restore termios.
    // A generic Read implementation cannot provide that guarantee.
    let stdin = io::stdin();
    let original = termios::tcgetattr(&stdin)?;
    let config = rpassword::ConfigBuilder::new()
        .input_file_path("/dev/stdin")
        .output_writer(io::stderr())
        .password_feedback_hide()
        .build();
    let line = rpassword::prompt_password_with_config(prompt, config).map(Zeroizing::new);
    // A paste can contain more than one line. Discard trailing private input
    // and clear the PENDIN flag macOS sets when canonical mode is restored.
    termios::tcsetattr(stdin, OptionalActions::Flush, &original)?;
    Ok(line?)
}

/// Read through EOF from a pipe. A private interactive request is one line.
/// Callers check the extra byte so an oversized value is never truncated.
pub(crate) fn read(limit: usize, private_prompt: Option<&str>) -> Result<Zeroizing<String>> {
    let stdin = io::stdin();
    if let Some(prompt) = private_prompt
        && stdin.is_terminal()
    {
        return hidden_line(prompt);
    }
    let mut text = Zeroizing::new(String::new());
    stdin.take(limit as u64 + 1).read_to_string(&mut text)?;
    Ok(text)
}
