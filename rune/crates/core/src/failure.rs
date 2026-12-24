//! What went wrong and what the person can safely do about it.
//! Messages never include a request body, a token or a raw diagnostic.

use lil_code_client::Error;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    /// The server answered with a v1 error envelope.
    #[error("{message}")]
    Rejected {
        status: u16,
        code: String,
        message: String,
    },
    /// Nothing reached the server.
    #[error("The local server isn’t reachable.")]
    Offline,
    /// The reply was lost. A command may have taken effect.
    #[error("The server didn’t confirm this. It may already have happened.")]
    Unconfirmed,
    /// The reply arrived but this build can't read it.
    #[error("This build can’t read the server’s reply. Check the result before trying again.")]
    Unreadable,
    #[error("This server speaks API version {0}. This app needs version 1.")]
    Unsupported(u64),
    /// Known locally before sending: this session lacks the grant.
    #[error("This connection doesn’t have the “{0}” permission.")]
    NotPermitted(String),
    /// The running server doesn't advertise the method, or describes it differently.
    #[error("This server doesn’t offer {0}. Use a matching build.")]
    Missing(String),
    #[error("{0}")]
    Service(ServiceProblem),
    /// Access was renewed, so the server would take the same request for a new one.
    #[error("Access was renewed after this was sent, so it can’t be sent again safely.")]
    Superseded,
    /// The request was refused locally before anything was sent.
    #[error("{0}")]
    Invalid(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ServiceProblem {
    #[error("The Lil Code server program is missing or isn’t safe to run.")]
    Helper,
    #[error("The saved credentials for this profile aren’t available.")]
    Credentials,
    #[error("Another server is using this profile. Connect to it with its address and token.")]
    Occupied,
    #[error("The local server denied access.")]
    Denied,
    #[error("The server’s identity changed. Reconnect before continuing.")]
    Changed,
    #[error("The server is busy. Let active work finish first.")]
    Busy,
    #[error("The running server has different provider settings. Stop it when it’s idle first.")]
    Configuration,
    #[error("This server doesn’t support the API this app needs.")]
    Incompatible,
}

/// The next step the protocol guide prescribes for a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// Fix the input. Sending the same thing again can't help.
    Edit,
    /// Reload the affected state, review it, then act with a fresh request.
    Refresh,
    /// The token, scope or restriction is wrong.
    Access,
    /// The server and app disagree about the API.
    Rediscover,
    /// Unknown outcome. Inspect first, then resend the identical request.
    Confirm,
    /// Unknown outcome outside the database. Inspect; an identical request
    /// never repeats the work, and a new one could.
    Inspect,
    /// Nothing happened yet. Try again when the server is back.
    Reconnect,
}

impl Failure {
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Rejected { code, .. } => Some(code),
            _ => None,
        }
    }

    pub fn is(&self, expected: &str) -> bool {
        self.code() == Some(expected)
    }

    pub fn recovery(&self) -> Recovery {
        match self {
            Self::Rejected { status, code, .. } => match (*status, code.as_str()) {
                (_, code) if code.ends_with("_uncertain") || code == "publication_unknown" => {
                    Recovery::Inspect
                }
                // The paired devices changed while the command was on its way.
                (_, "stale_group") => Recovery::Confirm,
                (_, "file_recovery" | "restore_conflict") => Recovery::Inspect,
                (_, "method_not_found") => Recovery::Rediscover,
                (400 | 413, _) => Recovery::Edit,
                (401 | 403, _) => Recovery::Access,
                (404 | 409, _) => Recovery::Refresh,
                // The guide asks for the original input and ID on both.
                (500..=599, _) => Recovery::Confirm,
                _ => Recovery::Refresh,
            },
            Self::Offline => Recovery::Reconnect,
            Self::Unconfirmed | Self::Unreadable => Recovery::Confirm,
            Self::Superseded => Recovery::Inspect,
            Self::Unsupported(_) | Self::Missing(_) => Recovery::Rediscover,
            Self::NotPermitted(_) => Recovery::Access,
            Self::Service(ServiceProblem::Busy) => Recovery::Refresh,
            Self::Service(_) => Recovery::Reconnect,
            Self::Invalid(_) => Recovery::Edit,
        }
    }

    /// The command may have changed something. Keep the frozen request.
    pub fn uncertain(&self) -> bool {
        matches!(self.recovery(), Recovery::Confirm | Recovery::Inspect)
    }

    /// On a retry: the server looked this command up and declined it. It
    /// refuses as busy, stopping or offline before looking, which settles
    /// nothing.
    pub fn answers_command(&self) -> bool {
        matches!(self, Self::Rejected { status, code, .. }
            if !matches!(status, 401 | 403) && !matches!(code.as_str(), "busy" | "stopping" | "offline"))
            && !self.uncertain()
    }

    /// The token no longer works. Cached private state must be discarded.
    pub fn revoked(&self) -> bool {
        matches!(self, Self::Rejected { status: 401, .. })
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Rejected {
                status,
                code,
                message,
            } => Self::Rejected {
                status,
                code,
                message,
            },
            Error::Transport(cause) if cause.is_connect() => Self::Offline,
            Error::Transport(_) => Self::Unconfirmed,
            Error::UnsupportedVersion(version) => Self::Unsupported(version),
            Error::InvalidEndpoint => Self::Invalid(
                "Use a numeric loopback address such as http://127.0.0.1:1234.".into(),
            ),
            Error::InvalidToken => Self::Invalid("That token isn’t valid.".into()),
            Error::InvalidMethod => Self::Invalid("That method name isn’t valid.".into()),
            _ => Self::Unreadable,
        }
    }
}

impl From<ServiceProblem> for Failure {
    fn from(problem: ServiceProblem) -> Self {
        Self::Service(problem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected(status: u16, code: &str) -> Failure {
        Failure::Rejected {
            status,
            code: code.into(),
            message: "m".into(),
        }
    }

    #[test]
    fn recovery_follows_the_protocol_guide() {
        for (status, code, expected) in [
            (400, "invalid_params", Recovery::Edit),
            (413, "request_too_large", Recovery::Edit),
            (401, "unauthorized", Recovery::Access),
            (403, "forbidden", Recovery::Access),
            (404, "method_not_found", Recovery::Rediscover),
            (404, "not_found", Recovery::Refresh),
            (409, "stale_turn", Recovery::Refresh),
            (409, "stale_group", Recovery::Confirm),
            (409, "request_conflict", Recovery::Refresh),
            (409, "git_uncertain", Recovery::Inspect),
            (409, "worktree_uncertain", Recovery::Inspect),
            (409, "resize_uncertain", Recovery::Inspect),
            (409, "publication_unknown", Recovery::Inspect),
            (500, "internal", Recovery::Confirm),
            (503, "owner_unavailable", Recovery::Confirm),
        ] {
            assert_eq!(
                rejected(status, code).recovery(),
                expected,
                "{status} {code}"
            );
        }
        assert!(Failure::Unconfirmed.uncertain() && Failure::Unreadable.uncertain());
        // None of these say what became of an earlier attempt.
        for (status, code) in [
            (409, "busy"),
            (409, "stopping"),
            (409, "offline"),
            (409, "stale_group"),
            (401, "unauthorized"),
            (403, "forbidden"),
            (500, "internal"),
        ] {
            assert!(!rejected(status, code).answers_command(), "{code}");
        }
        assert!(rejected(409, "stale_turn").answers_command());
        assert!(!Failure::Offline.uncertain() && !rejected(409, "stale_turn").uncertain());
    }
}
