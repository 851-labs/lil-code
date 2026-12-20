extension LilCodeAPI {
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

    /// One page in conversation order. The thread and pending approvals always describe the head,
    /// even when reading an older page. Only `before` is a paging cursor.
    public struct Transcript: Equatable, Sendable {
        public let sequence: Int64
        public let thread: ThreadRecord
        public let turns: [Turn]
        public let items: [Item]
        public let pending: [Approval]
        public let before: UInt64?
    }

    public struct Turn: Equatable, Sendable {
        public let threadID: String
        public let ownerID: String
        public let turnID: String
        public let number: UInt64
        public let access: String
        public let status: String
        public let error: String?

        public var knownStatus: ThreadSummary.Status? { ThreadSummary.Status(rawValue: status) }
    }

    public struct Item: Equatable, Sendable {
        public let threadID: String
        public let ownerID: String
        public let turnID: String
        public let itemID: String
        public let position: UInt64
        public let role: String
        public let text: String
        public let attachments: [Attachment]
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
