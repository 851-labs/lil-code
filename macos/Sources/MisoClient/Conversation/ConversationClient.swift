import Foundation

/// Only the request fields below cross into a transport. Credentials, SDK
/// requests and server identity stay in the authorized workspace.
package struct ConversationRequest {
    package enum Action {
        case submit(SavedDraft)
        case stop
        case decide(approval: String, details: String, allow: Bool)
    }

    package let threadID: String?
    package let action: Action
    /// New conversations have no thread ID. Keep the identity of their
    /// editor private to the client boundary, even across a client swap.
    let owner: ObjectIdentifier?
}

package struct ConversationReceipt {
    package let threadID: String
    enum Update {
        case workspace
        case stream(Conversation, events: @MainActor () -> AsyncStream<Event>?, newMessage: Bool)
        case row(ConnectedState.Row)
    }
    var update = Update.workspace

    package init(row: ConnectedState.Row) {
        threadID = row.id
        update = .row(row)
    }

    package init(threadID: String) {
        self.threadID = threadID
    }
}

package enum ConversationFailure: Error {
    case invalid, staleTurn, changed, denied, trustRequired, unsupported, conflict
}

/// Validation is synchronous. Only an accepted operation may reserve a request
/// ID, ask for confirmation, or run after the draft has been saved.
@MainActor package struct ConversationOperation {
    package typealias Confirm = @MainActor (@escaping @MainActor (Bool) -> Void) -> Void
    enum Work {
        case immediate(@MainActor (TurnContext) throws -> ConversationReceipt)
        case deferred(@MainActor () async throws -> ConversationReceipt)
    }

    let confirm: Confirm?
    let work: Work

    package init(confirm: Confirm? = nil, run: @escaping @MainActor () async throws -> ConversationReceipt) {
        self.confirm = confirm
        work = .deferred(run)
    }

    package init(immediate: @escaping @MainActor () throws -> ConversationReceipt) {
        confirm = nil
        work = .immediate { _ in try immediate() }
    }

    init(stream: @escaping @MainActor (TurnContext) throws -> ConversationReceipt) {
        confirm = nil
        work = .immediate(stream)
    }
}

@MainActor package struct ConversationClient {
    let prepare: @MainActor (ConversationRequest) throws -> ConversationOperation
    let refresh: @MainActor () async -> Void

    package init(
        for drafts: WindowDrafts? = nil,
        refresh: @escaping @MainActor () async -> Void = {},
        prepare: @escaping @MainActor (ConversationRequest) throws -> ConversationOperation
    ) {
        self.refresh = refresh
        if let drafts {
            self.prepare = { [weak drafts] request in
                guard let drafts, request.owner == ObjectIdentifier(drafts) else {
                    throw ConversationFailure.changed
                }
                return try prepare(request)
            }
        } else {
            self.prepare = prepare
        }
    }
}
