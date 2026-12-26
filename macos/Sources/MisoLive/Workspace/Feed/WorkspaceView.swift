import MisoSDK

/// A snapshot shared by windows with the same credentials. Generation orders
/// deliveries within one feed. Each transcript retains its server sequence.
package struct WorkspaceView: Sendable, Equatable {
    package enum Phase: Sendable, Equatable {
        case connecting, ready, retrying, denied, unsupported
    }

    package internal(set) var generation: UInt64 = 0
    package internal(set) var phase: Phase = .connecting
    package internal(set) var status: Int?
    package internal(set) var readFailed = false
    package internal(set) var projects: [MisoAPI.Project] = []
    package internal(set) var threads: [MisoAPI.ThreadRecord] = []
    package internal(set) var branches: [String: MisoAPI.BranchList] = [:]
    package internal(set) var transcripts: [String: FeedTranscript] = [:]
    package internal(set) var changes: [String: MisoAPI.SavedPatch] = [:]
}

/// The visible, contiguous history for one thread, including any requested older pages.
package struct FeedTranscript: Sendable, Equatable {
    package let sequence: Int64
    package internal(set) var thread: MisoAPI.ThreadRecord
    package internal(set) var turns: [MisoAPI.Turn]
    package internal(set) var entries: [MisoAPI.Entry]
    package internal(set) var question: MisoAPI.Question?
    package internal(set) var pending: [MisoAPI.Approval]
    package let before: UInt64?
}

extension FeedTranscript {
    init(prefix: MisoAPI.Transcript, history: FeedTranscript) {
        let existing = Set(history.turns.map(\.turnID))
        let entryIDs = Set(history.entries.map(\.entryID))
        let earlier = prefix.turns.filter { !existing.contains($0.turnID) }
        let additions = prefix.entries.filter { !existing.contains($0.turnID) && !entryIDs.contains($0.entryID) }
        self.init(
            sequence: prefix.sequence, thread: history.thread, turns: earlier + history.turns,
            entries: additions + history.entries, question: history.question, pending: history.pending,
            before: prefix.before)
    }

    /// Each page replaces whole turns, including removed or rewritten entries.
    /// After a long disconnect the old and new pages may have a gap. Start
    /// fresh in that case and let the server provide the next older cursor.
    init(head: MisoAPI.Transcript, history: FeedTranscript?) {
        sequence = head.sequence
        thread = head.thread
        question = head.question
        pending = head.pending
        guard let history, head.before != nil, let first = head.turns.first,
            let boundary = history.turns.firstIndex(where: { $0.turnID == first.turnID })
        else {
            turns = head.turns
            entries = head.entries
            before = head.before
            return
        }

        let replaced = Set(head.turns.map(\.turnID))
        let oldTurns = history.turns.prefix(boundary).filter { !replaced.contains($0.turnID) }
        let oldIDs = Set(oldTurns.map(\.turnID))
        let newEntries = Set(head.entries.map(\.entryID))
        turns = oldTurns + head.turns
        entries =
            history.entries.filter { oldIDs.contains($0.turnID) && !newEntries.contains($0.entryID) }
            + head.entries
        before = oldTurns.isEmpty ? head.before : history.before
    }
}

extension MisoAPI.Change {
    var affectsCatalog: Bool {
        switch self {
        case .thread, .account, .sidebar, .project, .removed("account", _), .removed("project", _),
            .removed("thread", _):
            true
        default: false
        }
    }
}
