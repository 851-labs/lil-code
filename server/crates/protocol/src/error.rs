//! Transport-neutral failures that server components can safely report.
//!
//! Codes and messages are static. Never forward SQL diagnostics, paths,
//! provider output or untrusted peer text. Each transport decides how to
//! represent a failure on its wire.

use std::fmt;

/// A server operation with a safe failure.
pub type Result<T> = std::result::Result<T, Error>;

/// Classification used by transports to select a response status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// Malformed request or unsupported input.
    Invalid,
    /// Missing or invalid authentication.
    Unauthorized,
    /// The caller lacks the required authority.
    Forbidden,
    /// The requested method or resource does not exist.
    NotFound,
    /// The current state prevents this operation.
    Conflict,
    /// The input exceeds a size limit.
    TooLarge,
    /// A required service is unavailable.
    Unavailable,
    /// An implementation failure with details withheld.
    Internal,
}

/// A failure safe to expose as a protocol [problem](crate::Problem).
#[derive(Debug)]
pub struct Error {
    /// Status category independent of transport.
    pub kind: Kind,
    /// Stable code for programmatic handling.
    pub code: &'static str,
    /// Short client-facing explanation.
    pub message: &'static str,
}

impl Error {
    /// Construct a failure from a reviewed code and message.
    pub const fn new(kind: Kind, code: &'static str, message: &'static str) -> Self {
        Self {
            kind,
            code,
            message,
        }
    }

    /// Reject a malformed request.
    pub const fn invalid(message: &'static str) -> Self {
        Self::new(Kind::Invalid, "invalid_params", message)
    }

    /// Report a conflict with the current state.
    pub const fn conflict(code: &'static str, message: &'static str) -> Self {
        Self::new(Kind::Conflict, code, message)
    }

    /// Report a missing resource without disclosing its identifier.
    pub const fn missing() -> Self {
        Self::new(Kind::NotFound, "not_found", "No matching resource")
    }

    /// Report an unrecognized method.
    pub const fn unknown_method() -> Self {
        Self::new(Kind::NotFound, "method_not_found", "Unknown method")
    }

    /// Require bearer authentication.
    pub const fn auth() -> Self {
        Self::new(Kind::Unauthorized, "unauthorized", "Bearer token required")
    }

    /// Deny an operation without revealing protected state.
    pub const fn forbidden() -> Self {
        Self::new(
            Kind::Forbidden,
            "forbidden",
            "This client cannot perform that operation",
        )
    }

    /// Hide implementation details on unexpected failures.
    pub const fn internal() -> Self {
        Self::new(
            Kind::Internal,
            "internal",
            "Server could not complete the operation",
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for Error {}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::internal()
    }
}
