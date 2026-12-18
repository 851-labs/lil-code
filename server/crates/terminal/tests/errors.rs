//! Stable, user-visible terminal errors contain no shell or host details.
use lil_code_protocol::error::{
    Error,
    Kind::{Conflict, Invalid},
};
use lil_code_terminal::Error::*;

#[test]
fn terminal_errors_preserve_public_codes() {
    for (error, kind, code) in [
        (InvalidSize, Invalid, "invalid_params"),
        (InvalidInput, Invalid, "invalid_params"),
        (InvalidRead, Invalid, "invalid_params"),
        (Limit, Conflict, "terminal_limit"),
        (Busy, Conflict, "terminal_busy"),
        (Exited, Conflict, "terminal_exited"),
        (Unavailable, Conflict, "terminal_unavailable"),
    ] {
        let public = Error::from(error);
        assert_eq!((public.kind, public.code), (kind, code));
    }
}
