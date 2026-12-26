import Foundation

extension MisoAPI {
    /// Only saved groups have a position from which the stream can resume.
    public enum ChangeGroup: Sendable, Equatable {
        case saved(cursor: String, changes: [Change])
        case reset
    }

    /// A whole record, a removal, or a piece of an assistant message.
    public enum Change: Sendable, Equatable {
        case text(Text)
        case entry(Entry)
        case thread(ThreadRecord)
        case turn(Turn)
        case approval(threadID: String, turnID: String, Approval?)
        case question(threadID: String, turnID: String, Question?)
        case project(Project, position: UInt)
        case account(AccountInfo)
        case sidebar(Sidebar)
        case removed(kind: String, id: String)
    }

    /// The first piece can arrive before any entry for this message.
    public struct Text: Sendable, Equatable {
        public let threadID: String
        public let ownerID: String
        public let turnID: String
        public let entryID: String
        public let position: UInt64
        public let offset: UInt64
        public let text: String
        public let phase: String?

        /// Offsets count UTF-8 bytes. Replaying an earlier piece leaves the snapshot intact.
        public func appending(to previous: Entry?) throws -> Entry {
            var prefix = ""
            var priorPhase: String?
            var files: [Attachment] = []
            if let previous {
                guard previous.entryID == entryID, previous.turnID == turnID, previous.threadID == threadID,
                    previous.ownerID == ownerID, previous.position == position,
                    case .message("assistant", let prior, let phase, let attachments) = previous.kind
                else { throw Failure.invalidResponse }
                if offset < prior.utf8.count { return previous }
                prefix = prior
                priorPhase = phase
                files = attachments
            }
            guard offset == prefix.utf8.count else { throw Failure.invalidResponse }
            return Entry(
                threadID: threadID, ownerID: ownerID, turnID: turnID, entryID: entryID, position: position,
                kind: .message(
                    role: "assistant", text: prefix + text, phase: phase ?? priorPhase, attachments: files))
        }
    }

    static func change(_ data: Data, type: String) throws -> Change? {
        guard
            [
                "text", "entry", "thread", "turn", "approval", "question", "project", "account", "sidebar",
                "removed",
            ]
            .contains(type)
        else { return nil }
        switch try JSONDecoder().decode(Components.Schemas.ChangeEvent.self, from: data) {
        case .case1(let value):
            guard hasReadIDs(value.threadId, value.ownerId, value.turnId, value.entryId)
            else { throw Failure.invalidResponse }
            return .text(
                Text(
                    threadID: value.threadId, ownerID: value.ownerId, turnID: value.turnId, entryID: value.entryId,
                    position: value.position, offset: value.offset, text: value.text, phase: value.phase))
        case .case2(let value):
            let h = value.entry.header
            guard hasReadIDs(h.threadId, h.ownerId, h.turnId, h.entryId) else { throw Failure.invalidResponse }
            return .entry(
                Entry(
                    threadID: h.threadId, ownerID: h.ownerId, turnID: h.turnId, entryID: h.entryId,
                    position: h.position, kind: try value.entry.kind()))
        case .case3(let value):
            return .thread(try ThreadRecord(value.thread))
        case .case4(let value):
            let turn = value.turn
            guard hasReadIDs(turn.threadId, turn.ownerId, turn.turnId) else { throw Failure.invalidResponse }
            return .turn(
                Turn(
                    threadID: turn.threadId, ownerID: turn.ownerId, turnID: turn.turnId, number: turn.number,
                    startedAt: turn.startedAt, finishedAt: turn.finishedAt, access: turn.access,
                    status: turn.status, error: turn.error))
        case .case5(let value):
            guard hasReadIDs(value.threadId, value.turnId) else { throw Failure.invalidResponse }
            let approval = try value.approval.map { record in
                guard record.threadId == value.threadId, record.turnId == value.turnId,
                    hasReadIDs(record.approvalId, record.agent)
                else { throw Failure.invalidResponse }
                return try Approval(record)
            }
            return .approval(threadID: value.threadId, turnID: value.turnId, approval)
        case .case6(let value):
            guard hasReadIDs(value.threadId, value.turnId) else { throw Failure.invalidResponse }
            let question = try value.question.map { record in
                guard record.threadId == value.threadId, record.turnId == value.turnId,
                    hasReadIDs(record.questionId)
                else { throw Failure.invalidResponse }
                return Question(
                    threadID: record.threadId, turnID: record.turnId, questionID: record.questionId,
                    fields: record.fields.map(Question.Field.init), expiresAt: record.expiresAt)
            }
            return .question(threadID: value.threadId, turnID: value.turnId, question)
        case .case7(let value):
            return .project(try project(value.project), position: value.position)
        case .case8(let value):
            return .account(try account(value.account))
        case .case9(let value):
            return .sidebar(try sidebar(value.sidebar))
        case .case10(let value):
            guard hasReadIDs(value.kind, value.id) else { throw Failure.invalidResponse }
            return .removed(kind: value.kind, id: value.id)
        }
    }
}

extension MisoAPI.Entry {
    /// Check attachments against the enclosing thread on both paths.
    public func belongs(to projectID: String?) -> Bool {
        guard case .message(_, _, _, let files) = kind else { return true }
        return files.allSatisfy { file in projectID?.utf8.elementsEqual(file.projectID.utf8) == true }
    }
}
