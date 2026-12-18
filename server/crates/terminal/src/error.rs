//! Host paths, PTY bytes and raw OS errors stay private.

/// Failures that a caller can safely report to a terminal client.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The dimensions are outside the supported range.
    InvalidSize,
    /// Invalid, empty or oversized input.
    InvalidInput,
    /// The cursor is ahead of the shell or the read limit is invalid.
    InvalidRead,
    /// All session slots are occupied.
    Limit,
    /// The input queue has no space available.
    Busy,
    /// The session has stopped accepting input or window changes.
    Exited,
    /// The shell or its pinned directory is unavailable.
    Unavailable,
}

impl Error {
    /// A fixed description that is independent of untrusted input.
    pub const fn message(self) -> &'static str {
        match self {
            Self::InvalidSize => "Rows and columns must be between 1 and 1000",
            Self::InvalidInput => "Send 1 to 16384 bytes of standard base64 terminal input",
            Self::InvalidRead => "Invalid terminal cursor or read limit",
            Self::Limit => "Close a terminal to free a slot",
            Self::Busy => "Retry when terminal input drains",
            Self::Exited => "This terminal has exited",
            Self::Unavailable => "Cannot open or control this local terminal",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Error {}

impl From<Error> for lil_code_protocol::error::Error {
    fn from(error: Error) -> Self {
        use Error::*;
        let message = error.message();
        match error {
            InvalidSize | InvalidInput | InvalidRead => Self::invalid(message),
            Limit => Self::conflict("terminal_limit", message),
            Busy => Self::conflict("terminal_busy", message),
            Exited => Self::conflict("terminal_exited", message),
            Unavailable => Self::conflict("terminal_unavailable", message),
        }
    }
}
