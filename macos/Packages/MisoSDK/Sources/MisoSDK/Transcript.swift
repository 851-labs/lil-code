extension MisoAPI {
    /// IDs are opaque server strings. The execution owner and provider account are distinct.
    public struct ThreadRecord: Equatable, Sendable {
        public struct Location: Equatable, Sendable {
            public let kind: String
            public let base: String?
        }

        public struct Parent: Equatable, Sendable {
            public let parentThreadID: String
            public let parentTurnID: String
        }

        public struct Origin: Equatable, Sendable {
            public let operation: String
            public let sourceThreadID: String
            public let sourceTurnID: String
            public let inheritedTurns: UInt64
            public let providerContext: String
            public let filesRestored: Bool
        }

        public struct Import: Equatable, Sendable {
            public let source: String
            public let fingerprint: String
            public let previewDigest: String
            public let historyOnly: Bool
        }

        public let threadID: String
        public let projectID: String?
        public let ownerID: String
        public let title: String
        public let agent: String
        public let accountID: String?
        public let model: String?
        public let effort: String?
        public let location: Location
        public let baseCommit: String?
        public let access: String
        public let turnID: String
        public let status: String
        public let updatedAt: UInt64
        public let pinned: Bool
        public let archived: Bool
        public let parent: Parent?
        public let origin: Origin?
        public let imported: Import?
        public let path: String?

        public var knownStatus: ThreadSummary.Status? { ThreadSummary.Status(rawValue: status) }
    }

    /// One page in conversation order. The thread, approvals and waiting question always describe the head,
    /// even when reading an older page. Only `before` is a paging cursor.
    public struct Transcript: Equatable, Sendable {
        public let cursor: String
        public let sequence: Int64
        public let thread: ThreadRecord
        public let turns: [Turn]
        public let entries: [Entry]
        public let question: Question?
        public let pending: [Approval]
        public let before: UInt64?
    }

    /// Times are Unix milliseconds on the execution owner.
    public struct Turn: Equatable, Sendable {
        public let threadID: String
        public let ownerID: String
        public let turnID: String
        public let number: UInt64
        public let startedAt: UInt64
        public let finishedAt: UInt64?
        public let access: String
        public let status: String
        public let error: String?

        public var knownStatus: ThreadSummary.Status? { ThreadSummary.Status(rawValue: status) }
    }

    /// A stable place in a turn, updated in place as the turn progresses.
    public struct Entry: Equatable, Sendable {
        public let threadID: String
        public let ownerID: String
        public let turnID: String
        public let entryID: String
        public let position: UInt64
        public let kind: Kind

        /// Unknown kinds retain their tag and position.
        public enum Kind: Equatable, Sendable {
            case message(role: String, text: String, phase: String?, attachments: [Attachment])
            case tool(state: String, call: ToolCall, output: String?)
            case plan(explanation: String?, steps: [PlanStep])
            case question(state: String, fields: [Question.Field], answers: [Question.Answer])
            case compaction(state: String)
            case unknown(String)
        }
    }

    /// Details can be absent while a tool runs or withheld by the host.
    public enum ToolCall: Equatable, Sendable {
        case command(command: String?, exitCode: Int32?)
        case read(path: String?)
        case list(path: String?)
        case search(query: String?, scope: String?)
        case edit(path: String?, created: Bool?, added: UInt64?, removed: UInt64?)
        case other
    }

    /// One step in the latest plan for a turn.
    public struct PlanStep: Equatable, Sendable {
        public let step: String
        public let status: String
    }

    /// A question still waiting on the execution owner, separate from history and approvals.
    public struct Question: Equatable, Sendable {
        public let threadID: String
        public let turnID: String
        public let questionID: String
        public let fields: [Field]
        public let expiresAt: UInt64

        /// A prompt with suggested answers and an optional free-text response.
        public struct Field: Equatable, Sendable {
            public let fieldID: String
            public let header: String
            public let question: String
            public let options: [Option]
            public let allowText: Bool
        }

        /// A suggested response to a field.
        public struct Option: Equatable, Sendable {
            public let label: String
            public let description: String
        }

        /// A saved response to a field.
        public struct Answer: Equatable, Sendable {
            public let fieldID: String
            public let value: String
        }
    }

    public struct Attachment: Equatable, Sendable {
        public let attachmentID: String
        public let projectID: String
        public let ownerID: String
        public let name: String
        public let mediaType: String
        public let byteLength: UInt
    }

    public struct Approval: Equatable, Sendable {
        public let threadID: String
        public let turnID: String
        public let approvalID: String
        public let agent: String
        public let cwd: String
        /// Present the complete action. A recognized kind alone never authorizes a decision.
        public let actionJSON: String
        public let kind: String?
        public let scope: String
        public let choices: [String]
        public let expiresAt: UInt64
    }
}
