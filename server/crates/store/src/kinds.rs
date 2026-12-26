//! Map of signed records and private rows. Values defined outside the store
//! have their keys beside the type in the runtime and their names here.

use miso_protocol::{
    Approval, Attachment, Binding, Grant, Grouping, Item, ListSubagents, Patch, Project, Question,
    QuestionAnswer, Receipt, TaskReceipt, TaskRun, Thread, Turn,
};
use std::{borrow::Cow, marker::PhantomData, path::PathBuf};

/// A signed record with a fixed JSON type.
///
/// ```compile_fail
/// use miso_store::{Db, kinds};
/// fn wrong_table(db: &Db) {
///     let _ = db.read(kinds::CHECKOUT, "id");
/// }
/// ```
/// ```compile_fail
/// use miso_store::{Db, kinds};
/// fn wrong_body(db: &Db) {
///     let _ = db.write(kinds::THREAD, "id", &true);
/// }
/// ```
pub struct Shared<T>(&'static str, PhantomData<fn() -> T>);

impl<T> Shared<T> {
    /// Declare a key alongside a runtime-owned value type.
    pub const fn new(name: &'static str) -> Self {
        Self(name, PhantomData)
    }

    /// The exact kind covered by the signature.
    pub const fn name(&self) -> &'static str {
        self.0
    }
}

/// A device-private row. Only per-task kinds need an allocated name.
pub struct Local<T>(Cow<'static, str>, PhantomData<fn() -> T>);

impl<T> Local<T> {
    /// Declare a key alongside a runtime-owned value type.
    pub const fn new(name: &'static str) -> Self {
        Self(Cow::Borrowed(name), PhantomData)
    }

    /// Inspect the exact stored shape in runtime fixture tests.
    #[cfg(feature = "test-support")]
    pub fn json_fixture(self) -> Local<serde_json::Value> {
        Local(self.0, PhantomData)
    }

    /// The kind stored in the private table.
    pub fn name(&self) -> &str {
        &self.0
    }
}

// The replica allowlist and validators match on the same names we sign.
macro_rules! shared {
    ($(#[$doc:meta] $key:ident: $ty:ty = $name:literal;)*) => {
        $(#[$doc] pub const $key: Shared<$ty> = Shared::new(wire::$key);)*

        /// Signed kind names for matching incoming records.
        pub mod wire {
            $(#[$doc] pub const $key: &str = $name;)*
            /// Profile by account ID or ApiKey by credential-prefixed ID (accounts).
            pub const ACCOUNT: &str = "account";
            /// One Preference per setting (accounts/preferences).
            pub const PREFERENCE: &str = "preference";
            /// History of tool, plan and question events by turn (threads/interaction).
            pub const INTERACTION: &str = "interaction";
        }
    };
}

shared! {
    /// Project identity and display name.
    PROJECT: Project = "project";
    /// Owner's path-free conversation summary.
    THREAD: Thread = "thread";
    /// One numbered attempt in a thread.
    TURN: Turn = "turn";
    /// A positioned transcript message.
    ITEM: Item = "item";
    /// File changes reviewed for a turn.
    PATCH: Patch = "patch";
    /// Immutable project upload with metadata and bytes.
    ATTACHMENT: Attachment = "attachment";
    /// Thread title override.
    TITLE: String = "title";
    /// Thread archive flag.
    ORGANIZATION: bool = "organization";
    /// Thread pin flag.
    PIN: bool = "pin";
    /// Explicit pin position by thread.
    PIN_ORDER: i64 = "pinOrder";
    /// Sidebar grouping preference.
    GROUPING: Grouping = "grouping";
    /// Section display name.
    SECTION: String = "section";
    /// Position of a section.
    SECTION_ORDER: i64 = "sectionOrder";
    /// Section ID by thread.
    SECTION_MEMBER: String = "sectionMember";
    /// Thread position within its section.
    MEMBER_ORDER: i64 = "memberOrder";
}

/// Private names whose types belong to the runtime or its other dependencies.
pub mod private {
    /// Signed roster at current and SocketAddr at listen (devices/roster).
    pub const GROUP: &str = "group";
    /// Active PendingInvite (devices/pairing).
    pub const INVITE: &str = "invite";
    /// Restore Checkpoint by turn (projects/restore).
    pub const RESTORE: &str = "restore";
    /// Prompt Queue by thread (threads/queue).
    pub const QUEUE: &str = "queue";
    /// Latest steering Instruction by thread (threads/queue/steering).
    pub const STEER: &str = "steer";
    /// StoredTask definition and original directory identity (tasks).
    pub const TASK: &str = "task";
    /// Approved extension digests by project (extensions).
    pub const EXTENSIONS: &str = "extensions";
    /// Tool registrations by project (mcp).
    pub const MCP: &str = "mcp";
}

/// Account bound to the agent's local sign-in.
pub const NATIVE_LOGIN: Local<String> = Local::new("nativeLogin");
/// Client grant by bearer hash.
pub const CLIENT: Local<Grant> = Local::new("client");
/// Bearer hash by client ID.
pub const CLIENT_ID: Local<String> = Local::new("clientId");
/// Project directory and trust flag.
pub const BINDING: Local<Binding> = Local::new("binding");
/// Device and inode of the bound project.
pub const BINDING_IDENTITY: Local<(u64, u64)> = Local::new("bindingIdentity");
/// Original project directory identity by thread.
pub const SOURCE: Local<(u64, u64)> = Local::new("source");
/// Checkout directory by thread.
pub const CHECKOUT: Local<PathBuf> = Local::new("checkout");
/// Device and inode of the thread's checkout.
pub const CHECKOUT_IDENTITY: Local<(u64, u64)> = Local::new("checkoutIdentity");
/// Whether the thread uses a native sign-in.
pub const NATIVE_SESSION: Local<bool> = Local::new("nativeSession");
/// Provider resume handle by thread.
pub const SESSION: Local<String> = Local::new("session");
/// Turn number rejected before a session was saved.
pub const LOGIN_REJECTED_AT: Local<u64> = Local::new("loginRejectedAt");
/// Pending approval by turn.
pub const APPROVAL: Local<Approval> = Local::new("approval");
/// Approval ID and unconsumed decision by turn.
pub const DECISION: Local<(String, bool)> = Local::new("decision");
/// Pending question by turn.
pub const QUESTION: Local<Question> = Local::new("question");
/// Question ID and ordered answers by turn.
pub const ANSWER: Local<(String, Vec<QuestionAnswer>)> = Local::new("answer");
/// Upload ownership by client and attachment.
pub const UPLOAD: Local<bool> = Local::new("upload");
/// Parent thread and turn by child thread.
pub const SUBAGENT: Local<ListSubagents> = Local::new("subagent");
/// Ordered child receipts by parent turn.
pub const SUBAGENTS: Local<Vec<Receipt>> = Local::new("subagents");
/// Last imported sequence by peer.
pub const CURSOR: Local<i64> = Local::new("cursor");
/// Last synchronization time by peer.
pub const SYNC_TIME: Local<u64> = Local::new("syncTime");
/// Join reservation fingerprint by owner request.
pub const JOINING: Local<[u8; 32]> = Local::new("joining");
/// Forwarded command fingerprint by owner request.
pub const FORWARDED: Local<[u8; 32]> = Local::new("forwarded");
/// Enabled scheduler generation.
pub const TASK_CONFIG: Local<String> = Local::new("taskConfig");
/// Next active due time by task.
pub const TASK_DUE: Local<u64> = Local::new("taskDue");

/// Run history by zero-padded run number within a task.
pub fn task_run(task: &str) -> Local<TaskRun> {
    Local(Cow::Owned(format!("taskRun:{task}")), PhantomData)
}

/// Reserved run number by scheduled time within a task.
pub fn task_slot(task: &str) -> Local<u64> {
    Local(Cow::Owned(format!("taskSlot:{task}")), PhantomData)
}

/// Accepted event receipt by event ID within a task.
pub fn task_event(task: &str) -> Local<TaskReceipt> {
    Local(Cow::Owned(format!("taskEvent:{task}")), PhantomData)
}
