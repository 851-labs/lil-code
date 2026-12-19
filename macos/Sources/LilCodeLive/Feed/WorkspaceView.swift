import LilCodeSDK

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
    package internal(set) var projects: [LilCodeAPI.Project] = []
    package internal(set) var threads: [LilCodeAPI.ThreadRecord] = []
    package internal(set) var branches: [String: LilCodeAPI.BranchList] = [:]
    package internal(set) var transcripts: [String: FeedTranscript] = [:]
    package internal(set) var changes: [String: LilCodeAPI.SavedPatch] = [:]
}

/// The visible, contiguous history for one thread, including any requested older pages.
package struct FeedTranscript: Sendable, Equatable {
    package let sequence: Int64
    package let thread: LilCodeAPI.ThreadRecord
    package let turns: [LilCodeAPI.Turn]
    package let items: [LilCodeAPI.Item]
    package let pending: [LilCodeAPI.Approval]
    package let before: UInt64?
}

extension FeedTranscript {
    init(prefix: LilCodeAPI.Transcript, history: FeedTranscript) {
        let existing = Set(history.turns.map(\.turnID))
        let itemIDs = Set(history.items.map(\.itemID))
        let earlier = prefix.turns.filter { !existing.contains($0.turnID) }
        let additions = prefix.items.filter { !existing.contains($0.turnID) && !itemIDs.contains($0.itemID) }
        self.init(
            sequence: prefix.sequence, thread: prefix.thread, turns: earlier + history.turns,
            items: additions + history.items, pending: prefix.pending, before: prefix.before)
    }

    /// Each page replaces whole turns, including removed or rewritten items.
    /// After a long disconnect the old and new pages may have a gap. Start
    /// fresh in that case and let the server provide the next older cursor.
    init(head: LilCodeAPI.Transcript, history: FeedTranscript?) {
        sequence = head.sequence
        thread = head.thread
        pending = head.pending
        guard let history, head.before != nil, let first = head.turns.first,
            let boundary = history.turns.firstIndex(where: { $0.turnID == first.turnID })
        else {
            turns = head.turns
            items = head.items
            before = head.before
            return
        }

        let replaced = Set(head.turns.map(\.turnID))
        let oldTurns = history.turns.prefix(boundary).filter { !replaced.contains($0.turnID) }
        let oldIDs = Set(oldTurns.map(\.turnID))
        let newItems = Set(head.items.map(\.itemID))
        turns = oldTurns + head.turns
        items = history.items.filter { oldIDs.contains($0.turnID) && !newItems.contains($0.itemID) } + head.items
        before = oldTurns.isEmpty ? head.before : history.before
    }
}
