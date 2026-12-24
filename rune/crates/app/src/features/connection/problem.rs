//! What to do about each way a connection can fail.

use super::saved::Way;
use lil_rune_core::{Failure, ServiceProblem};

/// What the button beside a problem does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    PickProgram,
    CheckAgain,
    UseAddress,
    JoinRunning,
    RenewAccess,
}

impl Fix {
    pub fn label(self) -> &'static str {
        match self {
            Self::PickProgram => "Choose program…",
            Self::CheckAgain => "Check again",
            Self::UseAddress => "Use an address and token",
            Self::JoinRunning => "Connect with its options",
            Self::RenewAccess => "Renew access…",
        }
    }
}

/// What the person was doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Connecting(Way),
    Stopping,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Advice {
    pub title: &'static str,
    pub words: String,
    pub fix: Option<Fix>,
}

pub fn advice(failure: &Failure, doing: Doing) -> Advice {
    let (title, next, fix) = match doing {
        Doing::Connecting(Way::Mac) => mac(failure),
        Doing::Connecting(Way::Address) => address(failure),
        Doing::Stopping => stopping(failure),
    };
    // The step usually says it all. A version or a missing method adds a fact.
    let words = match failure {
        _ if next.is_empty() => failure.to_string(),
        Failure::Unsupported(_) | Failure::Missing(_) => format!("{failure} {next}"),
        _ => next.to_owned(),
    };
    Advice { title, words, fix }
}

type Step = (&'static str, &'static str, Option<Fix>);

fn mac(failure: &Failure) -> Step {
    use ServiceProblem as P;
    match failure {
        Failure::Service(problem) => match problem {
            P::Helper => (
                "Can’t use the server program",
                "Choose a lil-code program that belongs to you and that no one else can change.",
                Some(Fix::PickProgram),
            ),
            P::Credentials => (
                "Can’t open this server’s data",
                "Unlock your keychain, allow access, then check again. Nothing was changed.",
                Some(Fix::CheckAgain),
            ),
            P::Occupied => (
                "Another server has this data open",
                "",
                Some(Fix::UseAddress),
            ),
            P::Denied => (
                "The server refused this app",
                "It’s running, but was started with other credentials. Stop it where it was started, then check again.",
                Some(Fix::CheckAgain),
            ),
            P::Changed => (
                "This isn’t the same server",
                "If its data folder was moved, put it back, then check again.",
                Some(Fix::CheckAgain),
            ),
            P::Busy => ("The server is busy", "", Some(Fix::CheckAgain)),
            P::Configuration => (
                "The server is running with other options",
                "It keeps the options it started with. Connect with those, or stop it when it’s idle and start it with yours.",
                Some(Fix::JoinRunning),
            ),
            P::Incompatible => (
                "This server doesn’t match the app",
                "Choose the lil-code program that came with this version of the app.",
                Some(Fix::PickProgram),
            ),
        },
        Failure::Rejected { status: 401, .. } => (
            "Access was removed",
            "The server no longer accepts this app’s tokens. Renew access to get new ones.",
            Some(Fix::RenewAccess),
        ),
        Failure::Unconfirmed => (
            "The server didn’t confirm that it started",
            "It may still be starting. Check again before you start it. If you set any options, make sure you trust and own each program.",
            Some(Fix::CheckAgain),
        ),
        Failure::Unreadable | Failure::Unsupported(_) | Failure::Missing(_) => (
            "This server doesn’t match the app",
            "Choose the lil-code program that came with this version of the app.",
            Some(Fix::PickProgram),
        ),
        Failure::Invalid(_) => ("Check the options", "", None),
        Failure::Offline => (
            "The server stopped answering",
            "Check again. If it won’t start, look at Server options. The address for paired devices must be this computer’s own, and has to stay the same once devices are paired.",
            Some(Fix::CheckAgain),
        ),
        Failure::Rejected { .. } | Failure::NotPermitted(_) | Failure::Superseded => {
            ("The server refused this", "", Some(Fix::CheckAgain))
        }
    }
}

fn address(failure: &Failure) -> Step {
    match failure {
        Failure::Rejected { status: 401, .. } => (
            "The server didn’t accept this token",
            "It may have been revoked or replaced, or another server may be answering here. An owner token changes each time the server starts. Enter a current one, or check the address.",
            None,
        ),
        Failure::Offline => (
            "Nothing is answering at this address",
            "Make sure the server is running and check the port. It can change when the server restarts.",
            None,
        ),
        Failure::Service(ServiceProblem::Changed) => (
            "A different server answered",
            "Its device ID isn’t the one you expected. Check the address. Clear the device ID only if you meant to switch servers.",
            None,
        ),
        Failure::Service(ServiceProblem::Credentials) => (
            "Can’t read the saved token",
            "Unlock your keychain and try again, or enter the token.",
            None,
        ),
        Failure::Unconfirmed => (
            "The server didn’t finish answering",
            "Check that it’s still running, then try again.",
            None,
        ),
        Failure::Unreadable => (
            "This doesn’t look like a Lil Code server",
            "Check the port. If it’s right, update this app or the server.",
            None,
        ),
        Failure::Unsupported(_) | Failure::Missing(_) => (
            "This server doesn’t match the app",
            "Update whichever is older.",
            None,
        ),
        Failure::Invalid(_) => ("Can’t connect yet", "", None),
        Failure::Service(_)
        | Failure::Rejected { .. }
        | Failure::NotPermitted(_)
        | Failure::Superseded => ("The server refused this connection", "", None),
    }
}

fn stopping(failure: &Failure) -> Step {
    match failure {
        Failure::Service(ServiceProblem::Busy) => (
            "The server is busy",
            "Turns, approvals, pairing and open terminals keep it running. Finish or stop them, then try again.",
            None,
        ),
        Failure::Service(ServiceProblem::Denied) => (
            "This app can’t stop the server",
            "Something else started it. Stop it there.",
            None,
        ),
        Failure::Service(ServiceProblem::Changed) => (
            "The server was replaced",
            "The new one is still running. Reconnect to see it.",
            None,
        ),
        Failure::Offline => (
            "The server isn’t running",
            "Reconnect to start it again.",
            None,
        ),
        Failure::Unconfirmed | Failure::Unreadable => (
            "The server didn’t confirm that it stopped",
            "Verify again to see whether it’s still running.",
            None,
        ),
        _ => ("The server is still running", "", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ServiceProblem as P;

    #[test]
    fn every_service_problem_has_its_own_next_step() {
        let every = [
            (P::Helper, Fix::PickProgram),
            (P::Credentials, Fix::CheckAgain),
            (P::Occupied, Fix::UseAddress),
            (P::Denied, Fix::CheckAgain),
            (P::Changed, Fix::CheckAgain),
            (P::Busy, Fix::CheckAgain),
            (P::Configuration, Fix::JoinRunning),
            (P::Incompatible, Fix::PickProgram),
        ];
        let mut titles = std::collections::BTreeSet::new();
        for (problem, fix) in every {
            let found = advice(&problem.into(), Doing::Connecting(Way::Mac));
            assert_eq!(found.fix, Some(fix), "{problem:?}");
            assert!(titles.insert(found.title), "{problem:?}");
        }
    }

    #[test]
    fn a_rejected_token_never_repeats_the_servers_words() {
        let failure = Failure::Rejected {
            status: 401,
            code: "unauthorized".into(),
            message: "echo".into(),
        };
        for way in [Way::Mac, Way::Address] {
            assert!(
                !advice(&failure, Doing::Connecting(way))
                    .words
                    .contains("echo")
            );
        }
    }
}
