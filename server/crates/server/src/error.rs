//! Errors safe to return to clients. Never include SQL, paths, provider
//! output or untrusted peer messages in a public error.

pub(crate) type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    Invalid,
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict,
    TooLarge,
    Unavailable,
    Internal,
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub(crate) struct Error {
    pub kind: Kind,
    pub code: &'static str,
    pub message: &'static str,
}

impl Error {
    pub(crate) const fn new(kind: Kind, code: &'static str, message: &'static str) -> Self {
        Self {
            kind,
            code,
            message,
        }
    }

    pub(crate) const fn invalid(message: &'static str) -> Self {
        Self::new(Kind::Invalid, "invalid_params", message)
    }

    pub(crate) const fn conflict(code: &'static str, message: &'static str) -> Self {
        Self::new(Kind::Conflict, code, message)
    }

    pub(crate) const fn missing() -> Self {
        Self::new(Kind::NotFound, "not_found", "No matching resource")
    }

    pub(crate) const fn unknown_method() -> Self {
        Self::new(Kind::NotFound, "method_not_found", "Unknown method")
    }

    pub(crate) const fn auth() -> Self {
        Self::new(Kind::Unauthorized, "unauthorized", "Bearer token required")
    }

    pub(crate) const fn forbidden() -> Self {
        Self::new(
            Kind::Forbidden,
            "forbidden",
            "This client cannot perform that operation",
        )
    }

    pub(crate) const fn internal() -> Self {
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
