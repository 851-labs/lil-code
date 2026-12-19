//! Errors never include raw request or response bodies.

/// Result of a command or event read.
pub type Result<T> = std::result::Result<T, Error>;

/// Transport failures and declared v1 command failures.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The URL is not a numeric loopback socket.
    #[error("Expected a loopback HTTP URL with a nonzero port")]
    InvalidEndpoint,
    /// A session token must be a nonempty printable string without whitespace.
    #[error("Invalid Lil Code session token")]
    InvalidToken,
    /// The method contains a path separator, whitespace or an empty component.
    #[error("Invalid API method name")]
    InvalidMethod,
    /// The HTTP request or response stream failed.
    #[error("Local API transport failed")]
    Transport(#[from] reqwest::Error),
    /// The server returned a structured v1 error.
    #[error("HTTP {status} {code} — {message}")]
    Rejected {
        /// HTTP status number.
        status: u16,
        /// Stable v1 error code.
        code: String,
        /// Explanation from the local server.
        message: String,
    },
    /// A typed server.hello probe returned an incompatible protocol major.
    #[error("Unsupported server API version {0} (expected 1)")]
    UnsupportedVersion(u64),
    /// The response was malformed or had an unexpected status or media type.
    #[error("Invalid local API response (HTTP {0})")]
    InvalidResponse(u16),
    /// The response exceeded the configured byte limit.
    #[error("Response exceeds {0} bytes")]
    ResponseTooLarge(usize),
    /// A complete v1 event could not be decoded.
    #[error("Invalid refresh notification")]
    InvalidEvent,
}
