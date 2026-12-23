import Foundation

extension Conversation {
    enum Change { case content, refresh, ended }

    /// Both the shared sample service and isolated preview clients reduce
    /// the same ordered events. No view or client is involved in this decision.
    mutating func apply(_ event: Event) -> Change {
        switch event {
        case .append(let block):
            endCompaction()
            entries.append(Entry(block))
        case .work(let item, let work): receive(work, id: item)
        case .delta(let text):
            endCompaction()
            if entries.isEmpty || !entries[entries.count - 1].block.appendToReply(text) {
                entries.append(Entry(.reply(text)))
            }
        case .change(let change):
            changes.removeAll { $0.id == change.id }
            changes.append(change)
            return .refresh
        case .failed(let reason):
            finishTurn(.failed)
            phase = .failed(reason)
            return .ended
        case .request(let approval):
            endCompaction()
            phase = .waiting(approval)
            return .ended
        case .finished:
            finishTurn(.completed)
            phase = .idle
            return .ended
        }

        return .content
    }
}

extension Block {
    fileprivate mutating func appendToReply(_ delta: String) -> Bool {
        // Move the payload out of the enum so uniquely held replies can grow
        // in place. A snapshot held by another window still gets copy-on-write.
        switch consume self {
        case .reply(var text):
            text.append(delta)
            self = .reply(text)
            return true
        case let other:
            self = other
            return false
        }
    }
}
