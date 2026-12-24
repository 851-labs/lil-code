import Foundation

/// The exact selection that produced a command. A failed turn can be run
/// again without reusing the editor or repeating an approval.
struct TurnContext {
    enum Intent {
        case send, retryPending, retryFailed, stop
        case respond(Approval, Bool)
    }

    let intent: Intent
    let threadID: String?
    let current: Conversation?
    let project: String
    let input: Draft
    let initialModel: String?
    let headTurnID: String?

    /// Project a local receipt only when a client supplies ordered events.
    /// A server-backed client supplies its own authoritative snapshots.
    func startingTurn() -> (Conversation, Turn?) {
        var next: Conversation
        if let current {
            next = current
        } else {
            let text = input.text.trimmingCharacters(in: .whitespacesAndNewlines)
            let title = String(text.prefix(72)).replacingOccurrences(of: "\n", with: " ")
            next = Conversation(project: project, title: title, draft: input)
        }

        var decision: (Approval, Bool)?
        switch intent {
        case .send, .retryPending:
            next.draft.text = ""
            next.draft.access = .none
            next.submitted = input
            next.entries.append(Entry(.prompt(input.text)))
            next.age = "now"
        case .retryFailed:
            next.entries.append(Entry(.status("Retrying"), turn: TurnRecord(outcome: .running, started: Date())))
        case .respond(let approval, let allow):
            let result = allow ? "Approved once" : "Declined"
            next.entries.append(Entry(.status("\(result) · \(approval.action)")))
            decision = (approval, allow)
        case .stop:
            let notice = Entry(.status("Stopped"))
            next.finishTurn(.stopped(notice: notice.id))
            next.entries.append(notice)
            next.phase = .idle
            return (next, nil)
        }
        if let start = next.turnStart, next.entries[start].turn == nil {
            next.entries[start].turn = TurnRecord(outcome: .running, started: Date())
        }
        next.phase = .streaming
        return (next, Turn(threadID: next.id, project: project, input: input, decision: decision))
    }
}

extension ConversationClient {
    static func streaming(_ source: any ConversationSamples, updates: WindowUpdates?) -> Self {
        Self { _ in
            ConversationOperation(stream: { context in
                let (thread, turn) = context.startingTurn()
                var receipt = ConversationReceipt(threadID: thread.id.uuidString)
                let events: AsyncStream<Event>?
                if let updates {
                    guard updates.publish(thread, turn: turn) else { throw ConversationFailure.staleTurn }
                    events = nil
                } else {
                    events = turn.map(source.run)
                }
                let newMessage: Bool
                switch context.intent {
                case .send, .retryPending: newMessage = true
                default: newMessage = false
                }
                receipt.update = .stream(thread, events, newMessage: newMessage)
                return receipt
            })
        }
    }
}
