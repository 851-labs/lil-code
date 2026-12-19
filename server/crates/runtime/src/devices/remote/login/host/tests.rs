//! A valid group member cannot finish somebody else's outstanding sign-in.

use super::{Finish, Outcome, Sessions, Slot};
use crate::devices::remote::login::{Agent, Key, Pin};
use serde_json::json;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

fn reply() -> Finish {
    Finish {
        answer: serde_json::from_value(json!({"state":"test","code":"stand-in"})).unwrap(),
        reply: oneshot::channel().0,
    }
}

fn pin() -> Pin {
    Pin {
        peer: "controller".into(),
        roster: "generation".into(),
        key: Key {
            agent: Agent::Claude,
            account_id: "account".into(),
            login_id: crate::uid(),
        },
    }
}

#[test]
fn only_the_initiating_member_can_deliver_one_matching_return() {
    let sessions = Sessions::default();
    let approved = pin();
    let (tx, mut rx) = oneshot::channel();
    sessions
        .reserve(Slot {
            pin: approved.clone(),
            finish: Some(tx),
            cancel: CancellationToken::new(),
            cancelled: None,
        })
        .unwrap();
    assert!(sessions.busy());
    let mut other_account = approved.clone();
    other_account.key.account_id = "different".into();
    let mut other_provider = approved.clone();
    other_provider.key.agent = Agent::Codex;
    for other in [
        Pin {
            peer: "member".into(),
            ..approved.clone()
        },
        Pin {
            roster: "changed".into(),
            ..approved.clone()
        },
        other_account,
        other_provider,
        pin(),
    ] {
        assert_eq!(
            sessions.complete(&other, reply()).unwrap_err().code,
            "login_expired"
        );
    }
    sessions.complete(&approved, reply()).unwrap();
    assert_eq!(
        sessions
            .cancel(&approved, oneshot::channel().0)
            .unwrap_err()
            .code,
        "login_expired"
    );
    assert!(rx.try_recv().is_ok());
    assert_eq!(
        sessions.complete(&approved, reply()).unwrap_err().code,
        "login_expired"
    );
    sessions.release(&approved);
    assert!(!sessions.busy());
}

#[test]
fn cancellation_wins_before_the_callback_is_claimed() {
    let sessions = Sessions::default();
    let pin = pin();
    let cancel = CancellationToken::new();
    let (tx, mut rx) = oneshot::channel();
    sessions
        .reserve(Slot {
            pin: pin.clone(),
            finish: Some(tx),
            cancel: cancel.clone(),
            cancelled: None,
        })
        .unwrap();
    let (response, mut ack) = oneshot::channel();
    sessions.cancel(&pin, response).unwrap();
    assert!(cancel.is_cancelled());
    assert!(sessions.busy());
    assert!(matches!(
        ack.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    assert_eq!(
        sessions.complete(&pin, reply()).unwrap_err().code,
        "login_cancelled"
    );
    assert!(rx.try_recv().is_err());
    sessions.release(&pin);
    assert!(matches!(ack.try_recv(), Ok(Ok(Outcome::Cancelled))));
    assert!(!sessions.busy());
}
