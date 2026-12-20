//! Provider accounts, model inspection and preferences.

use super::{
    Method,
    Permission::{Owner, Scoped},
};
use crate::{
    Account, Accounts, Ack, AgentInspection, Agents, BindAccount, Empty, InspectAgent, Preferences,
    RemoveAccount, SaveAccount, Scope, SetPreference,
};
use serde_json::json;

pub const ACCOUNT_BIND: Method<BindAccount, Account> = Method::mutation(
    "account.bind",
    Owner,
    "Connect or disconnect a subscription on this device for all projects",
    || json!({"requestId": "ab1", "accountId": "a1", "connected": true}),
);

pub const ACCOUNT_LIST: Method<Empty, Accounts> = Method::query(
    "account.list",
    Scoped(Scope::Read),
    "List named accounts without credentials",
    || json!({}),
);

pub const ACCOUNT_REMOVE: Method<RemoveAccount, Ack> = Method::mutation(
    "account.remove",
    Owner,
    "Remove a named account and credential from the group",
    || json!({"requestId": "ar1", "accountId": "a1"}),
);

pub const ACCOUNT_SAVE: Method<SaveAccount, Account> = Method::mutation(
    "account.save",
    Owner,
    "Create or rename an account, or update its API key without changing billing methods",
    || json!({"requestId": "as1", "agent": "codex", "auth": "subscription", "name": "Work"}),
);

pub const AGENT_INSPECT: Method<InspectAgent, AgentInspection> = Method::query(
    "agent.inspect",
    Owner,
    "Inspect a local agent and optional account without starting a turn",
    || json!({"agent": "codex"}),
);

pub const AGENT_LIST: Method<Empty, Agents> = Method::query(
    "agent.list",
    Scoped(Scope::Read),
    "Discover configured agents",
    || json!({}),
);

pub const PREFERENCES_READ: Method<Empty, Preferences> = Method::query(
    "preferences.read",
    Scoped(Scope::Read),
    "Read shared theme, defaults and shortcuts",
    || json!({}),
);

pub const PREFERENCES_SET: Method<SetPreference, Preferences> = Method::mutation(
    "preferences.set",
    Owner,
    "Update one shared preference or shortcut",
    || json!({"requestId": "ps1", "key": "theme", "value": "dark"}),
);
