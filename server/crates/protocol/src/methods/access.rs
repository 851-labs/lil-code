//! Discovery and client access.

use super::{
    Method,
    Permission::{Discover, Owner},
};
use crate::{Ack, Catalog, Describe, Description, Empty, Grant, Hello, Issue, Issued, Revoke};
use serde_json::json;

pub const API_DESCRIBE: Method<Describe, Description> = Method::query(
    "api.describe",
    Discover,
    "Read one method's schemas and example",
    || json!({"method": "project.list"}),
);

pub const API_LIST: Method<Empty, Catalog> =
    Method::query("api.list", Discover, "List installed methods", || json!({}));

pub const CLIENT_CURRENT: Method<Empty, Grant> = Method::query(
    "client.current",
    Discover,
    "Read this client's current grants",
    || json!({}),
);

pub const CLIENT_ISSUE: Method<Issue, Issued> = Method::mutation(
    "client.issue",
    Owner,
    "Grant client scopes, optionally limited to a project, an account, or both",
    || json!({"requestId": "r1", "scopes": ["read"]}),
);

pub const CLIENT_REVOKE: Method<Revoke, Ack> = Method::mutation(
    "client.revoke",
    Owner,
    "Invalidate a client token",
    || json!({"requestId": "r2", "clientId": "c1"}),
);

pub const SERVER_HELLO: Method<Empty, Hello> = Method::query(
    "server.hello",
    Discover,
    "Get protocol version and limits",
    || json!({}),
);
