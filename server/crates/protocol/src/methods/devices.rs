//! Pairing, membership and commands for a remote execution owner.

use super::{Method, Permission::Owner};
use crate::{
    Ack, Cancel, Devices, Empty, Invitation, Invite, Join, ListApprovals, LiveApprovals, Receipt,
    Remote, RemoveDevice, Respond, StartThread, StartTurn,
};
use serde_json::json;

pub const DEVICE_INVITE: Method<Invite, Invitation> = Method::mutation(
    "device.invite",
    Owner,
    "Create a single-use five minute invitation with a QR code",
    || json!({"requestId": "invite-1"}),
);

pub const DEVICE_JOIN: Method<Join, Ack> = Method::mutation(
    "device.join",
    Owner,
    "Join a group as a full member",
    || json!({"requestId": "join-1", "code": "INVITATION"}),
);

pub const DEVICE_LIST: Method<Empty, Devices> = Method::query(
    "device.list",
    Owner,
    "Inspect paired devices and last successful exchange",
    || json!({}),
);

pub const DEVICE_REVOKE: Method<RemoveDevice, Ack> = Method::mutation(
    "device.revoke",
    Owner,
    "Remove a paired device",
    || json!({"requestId": "remove-1", "deviceId": "device-b"}),
);

pub const REMOTE_APPROVAL_LIST: Method<Remote<ListApprovals>, LiveApprovals> = Method::query(
    "remote.approval.list",
    Owner,
    "Read pending actions directly from the live thread owner",
    || json!({"ownerId": "device-b", "threadId": "t1"}),
);

pub const REMOTE_APPROVAL_RESPOND: Method<Remote<Respond>, Ack> = Method::mutation(
    "remote.approval.respond",
    Owner,
    "Answer one live approval on its owner",
    || {
        json!({
            "ownerId": "device-b",
            "requestId": "r-answer",
            "threadId": "t1",
            "turnId": "u1",
            "approvalId": "a1",
            "decision": "deny"
        })
    },
);

pub const REMOTE_THREAD_START: Method<Remote<StartThread>, Receipt> = Method::mutation(
    "remote.thread.start",
    Owner,
    "Start on a paired device using its local project binding",
    || {
        json!({
            "ownerId": "device-b",
            "requestId": "r-start",
            "projectId": "p1",
            "agent": "fake",
            "prompt": "ask"
        })
    },
);

pub const REMOTE_TURN_CANCEL: Method<Remote<Cancel>, Ack> = Method::mutation(
    "remote.turn.cancel",
    Owner,
    "Stop the named turn on its owner",
    || {
        json!({
            "ownerId": "device-b",
            "requestId": "r-stop",
            "threadId": "t1",
            "turnId": "u1"
        })
    },
);

pub const REMOTE_TURN_START: Method<Remote<StartTurn>, Receipt> = Method::mutation(
    "remote.turn.start",
    Owner,
    "Send a follow-up to the live thread owner",
    || {
        json!({
            "ownerId": "device-b",
            "requestId": "r-follow",
            "threadId": "t1",
            "prompt": "hello"
        })
    },
);
