//! Errors safe to return to clients. Never include SQL, paths, provider
//! output or untrusted peer messages in a public error.

/// Result of a runtime operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Stable failure categories shared by embedders.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// Invalid request.
    Invalid,
    /// Authentication required.
    Unauthorized,
    /// Insufficient permissions.
    Forbidden,
    /// Missing resource or method.
    NotFound,
    /// Conflicting state.
    Conflict,
    /// Request exceeds a limit.
    TooLarge,
    /// Service unavailable.
    Unavailable,
    /// Internal failure.
    Internal,
}

/// A sanitized failure suitable for returning to a client.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    /// Failure category.
    pub kind: Kind,
    /// Machine-readable client code.
    pub code: &'static str,
    /// Safe information for the caller.
    pub message: &'static str,
}

impl Error {
    /// Construct an error using fixed, public text.
    pub const fn new(kind: Kind, code: &'static str, message: &'static str) -> Self {
        Self {
            kind,
            code,
            message,
        }
    }

    /// Reject invalid parameters.
    pub const fn invalid(message: &'static str) -> Self {
        Self::new(Kind::Invalid, "invalid_params", message)
    }

    /// Reject a command that conflicts with current state.
    pub const fn conflict(code: &'static str, message: &'static str) -> Self {
        Self::new(Kind::Conflict, code, message)
    }

    /// Report a missing resource.
    pub const fn missing() -> Self {
        Self::new(Kind::NotFound, "not_found", "No matching resource")
    }

    /// Reject an unrecognized command.
    pub const fn unknown_method() -> Self {
        Self::new(Kind::NotFound, "method_not_found", "Unknown method")
    }

    /// Reject a missing or invalid credential.
    pub const fn auth() -> Self {
        Self::new(Kind::Unauthorized, "unauthorized", "Bearer token required")
    }

    /// Reject an unauthorized operation.
    pub const fn forbidden() -> Self {
        Self::new(
            Kind::Forbidden,
            "forbidden",
            "This client cannot perform that operation",
        )
    }

    /// Hide the underlying implementation error.
    pub const fn internal() -> Self {
        Self::new(
            Kind::Internal,
            "internal",
            "Server could not complete the operation",
        )
    }
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::internal()
    }
}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::internal()
    }
}
