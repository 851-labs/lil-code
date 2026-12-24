//! Conversation reads that keep values this build doesn't recognize. An
//! unknown status is shown as unknown. It never implies completion, access
//! or permission to act.

use crate::{Failure, reply};
use lil_code_protocol::{
    Access, AttachmentRef, HistoryOrigin, ImportOrigin, InteractionEvent, ListSubagents, Question,
    ReasoningEffort, Status,
};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

/// A string enum from the server, known or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open<T> {
    Known(T),
    Unknown(String),
}

impl<T: Copy> Open<T> {
    pub fn known(&self) -> Option<T> {
        match self {
            Self::Known(value) => Some(*value),
            Self::Unknown(_) => None,
        }
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Open<T> {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let name = String::deserialize(input)?;
        Ok(serde_json::from_value(Value::String(name.clone()))
            .map_or(Self::Unknown(name), Self::Known))
    }
}

/// A structured value from the server, known or not.
#[derive(Clone, Debug, PartialEq)]
pub enum Kept<T> {
    Known(T),
    Unknown(Value),
}

impl<T> Kept<T> {
    pub fn known(&self) -> Option<&T> {
        match self {
            Self::Known(value) => Some(value),
            Self::Unknown(_) => None,
        }
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Kept<T> {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(input)?;
        Ok(reply::decode(value.to_string().as_bytes()).map_or(Self::Unknown(value), Self::Known))
    }
}

/// Whether work may still be happening.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Active,
    Finished,
    /// Never treat this as finished.
    Unknown,
}

impl Open<Status> {
    pub fn activity(&self) -> Activity {
        match self {
            Self::Known(status) if status.active() => Activity::Active,
            Self::Known(_) => Activity::Finished,
            Self::Unknown(_) => Activity::Unknown,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub kind: String,
    #[serde(default)]
    pub base: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub thread_id: String,
    pub project_id: Option<String>,
    pub owner_id: String,
    pub title: String,
    pub agent: String,
    pub account_id: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<Open<ReasoningEffort>>,
    pub location: Place,
    pub base_commit: Option<String>,
    pub access: Open<Access>,
    pub turn_id: String,
    pub status: Open<Status>,
    pub updated_at: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub parent: Option<Kept<ListSubagents>>,
    #[serde(default)]
    pub origin: Option<Kept<HistoryOrigin>>,
    #[serde(default)]
    pub imported: Option<Kept<ImportOrigin>>,
    pub path: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct Threads {
    pub threads: Vec<Thread>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub thread_id: String,
    pub owner_id: String,
    pub turn_id: String,
    pub number: u64,
    pub access: Open<Access>,
    pub status: Open<Status>,
    pub error: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub thread_id: String,
    pub owner_id: String,
    pub turn_id: String,
    pub item_id: String,
    pub position: u64,
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<Kept<AttachmentRef>>,
}

#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub thread_id: String,
    pub turn_id: String,
    pub approval_id: String,
    pub agent: String,
    pub cwd: String,
    pub action: Value,
    pub scope: String,
    pub choices: Vec<String>,
    pub expires_at: u64,
}

impl Approval {
    /// Offer Allow only for the exact shape this build understands.
    pub fn can_allow(&self) -> bool {
        self.scope == "once" && self.choices.iter().any(|c| c == "allowOnce")
    }

    pub fn can_deny(&self) -> bool {
        self.choices.iter().any(|c| c == "deny")
    }
}

#[derive(Clone, Deserialize)]
pub struct Snapshot {
    pub seq: i64,
    pub thread: Thread,
    pub turns: Vec<Turn>,
    pub items: Vec<Item>,
    pub pending: Vec<Approval>,
    pub before: Option<u64>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interaction {
    pub seq: i64,
    pub thread_id: String,
    pub turn_id: String,
    pub owner_id: String,
    pub events: Vec<Kept<InteractionEvent>>,
    /// An unfamiliar question is left unanswered.
    pub pending: Option<Kept<Question>>,
}

/// Decode a raw reply into one of these models.
pub fn read<T: DeserializeOwned>(value: &Value) -> Result<T, Failure> {
    reply::decode(value.to_string().as_bytes()).map_err(|_| Failure::Unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_values_survive_and_never_read_as_finished() {
        let thread: Thread = read(&json!({
            "threadId":"t","projectId":null,"ownerId":"d","title":"T","agent":"fake","accountId":null,
            "model":null,"location":{"kind":"cloudSandbox","region":"x"},"baseCommit":null,"access":"admin",
            "turnId":"u","status":"hibernating","updatedAt":1,"path":null,"addedLater":true
        }))
        .unwrap();
        assert!(thread.status == Open::Unknown("hibernating".into()));
        assert_eq!(thread.status.activity(), Activity::Unknown);
        assert!(thread.access.known().is_none());
        assert_eq!(thread.location.kind, "cloudSandbox");
    }

    #[test]
    fn only_a_familiar_single_use_action_can_be_allowed() {
        let mut item: Approval = read(&json!({
            "threadId":"t","turnId":"u","approvalId":"a","agent":"fake","cwd":"/","action":{},
            "scope":"once","choices":["allowOnce","deny"],"expiresAt":1
        }))
        .unwrap();
        assert!(item.can_allow() && item.can_deny());
        item.scope = "session".into();
        assert!(!item.can_allow() && item.can_deny());
        item.choices = vec!["allowForever".into()];
        assert!(!item.can_allow() && !item.can_deny());
    }
}
