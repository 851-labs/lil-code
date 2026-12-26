import MisoSDK

extension FeedTranscript {
    /// A page can be ahead of the stream. Replacements use stable IDs and
    /// replayed text only contributes bytes missing from the message.
    func applying(_ changes: [MisoAPI.Change]) throws -> Self {
        var next = self
        for change in changes {
            if case .thread(let row) = change, row.threadID == thread.threadID {
                guard thread.matches(row) else { throw MisoAPI.Failure.invalidResponse }
                next.thread = row
            }
            if case .turn(let turn) = change, sameID(turn.threadID, thread.threadID) {
                guard sameID(turn.ownerID, thread.ownerID) else { throw MisoAPI.Failure.invalidResponse }
                if let index = next.turns.firstIndex(where: { $0.turnID == turn.turnID }) {
                    next.turns[index] = turn
                } else if turn.number >= (before ?? 0) {
                    let index = next.turns.firstIndex { $0.number > turn.number } ?? next.turns.endIndex
                    next.turns.insert(turn, at: index)
                }
            }
        }
        if next.thread.turnID != thread.turnID {
            next.pending = []
            next.question = nil
        }
        for change in changes {
            switch change {
            case .entry(let entry) where sameID(entry.threadID, thread.threadID):
                if !next.outsidePage(entry.turnID) { try next.replace(entry) }
            case .text(let text) where sameID(text.threadID, thread.threadID):
                if next.outsidePage(text.turnID) { continue }
                let previous = next.entries.first { $0.entryID == text.entryID }
                try next.replace(text.appending(to: previous))
            case .approval(let id, let turn, let approval)
            where sameID(id, thread.threadID) && sameID(turn, next.thread.turnID):
                guard approval == nil || approval?.agent == thread.agent else {
                    throw MisoAPI.Failure.invalidResponse
                }
                next.pending = approval.map { [$0] } ?? []
            case .question(let id, let turn, let question)
            where sameID(id, thread.threadID) && sameID(turn, next.thread.turnID):
                next.question = question
            case .removed("turn", let id):
                next.turns.removeAll { $0.turnID == id }
                next.entries.removeAll { $0.turnID == id }
                next.pending.removeAll { $0.turnID == id }
                if next.question?.turnID == id { next.question = nil }
            case .removed("entry", let id):
                next.entries.removeAll { $0.entryID == id }
            default: break
            }
        }
        return next
    }

    // An older turn may have been paged out before this stream caught up.
    private func outsidePage(_ id: String) -> Bool {
        before != nil && thread.turnID != id && !turns.contains { $0.turnID == id }
    }

    private mutating func replace(_ entry: MisoAPI.Entry) throws {
        guard sameID(entry.ownerID, thread.ownerID), entry.belongs(to: thread.projectID),
            let turn = turns.firstIndex(where: { $0.turnID == entry.turnID })
        else { throw MisoAPI.Failure.invalidResponse }
        if let index = entries.firstIndex(where: { $0.entryID == entry.entryID }) {
            guard entries[index].position == entry.position, entries[index].turnID == entry.turnID
            else { throw MisoAPI.Failure.invalidResponse }
            entries[index] = entry
        } else {
            let later = Set(turns.dropFirst(turn + 1).map(\.turnID))
            let index = entries.firstIndex {
                later.contains($0.turnID) || ($0.turnID == entry.turnID && $0.position > entry.position)
            }
            entries.insert(entry, at: index ?? entries.endIndex)
        }
    }
}
