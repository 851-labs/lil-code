import LilCodeClient
import LilCodeSDK

extension WorkspaceAccess {
    /// Bind an effect to the exact authorized snapshot that produced the
    /// controls. The SDK rechecks the grant and the approval at execution.
    @MainActor func operation(
        for request: ConversationRequest, in snapshot: WorkspaceView, display: ConnectedState,
        confirm: @escaping @MainActor (String, Bool, @escaping @MainActor (Bool) -> Void) -> Void
    ) throws -> ConversationOperation {
        let id = request.threadID
        guard id == display.selected, !display.locked, !display.browsing else { throw ConversationFailure.changed }
        let history = id.flatMap { snapshot.transcripts[$0] }
        if let id {
            guard let row = history?.thread, row.threadID == id, permits(row) else {
                throw ConversationFailure.changed
            }
        }
        switch request.action {
        case .submit(let draft):
            guard display.canSend || display.recovery == .retry else { throw ConversationFailure.denied }
            let mutation: LilCodeAPI.PreparedMutation<LilCodeAPI.Receipt>
            do {
                mutation = try prepare(draft, threadID: id)
            } catch {
                throw ConversationFailure.invalid
            }
            return .live {
                do {
                    return try await submit(mutation).threadID
                } catch LilCodeAPI.Failure.server(409, "stale_turn", _) {
                    throw ConversationFailure.staleTurn
                }
            }
        case .stop:
            guard display.canStop, let row = history?.thread else { throw ConversationFailure.denied }
            return .live {
                try await cancel(row)
                return row.threadID
            }
        case .decide(let approval, let details, let allow):
            guard display.canDecide, let history else { throw ConversationFailure.denied }
            let shown = review(history.thread, turn: history.turns.last, pending: history.pending)
            guard let pending = shown.approval, pending.approvalID.utf8.elementsEqual(approval.utf8),
                shown.details.utf8.elementsEqual(details.utf8)
            else { throw ConversationFailure.changed }
            let ask: ConversationOperation.Confirm = { reply in confirm(shown.details, allow, reply) }
            return .live(confirm: ask) {
                try await decide(allow ? .allowOnce : .deny, shown: shown)
                return pending.threadID
            }
        }
    }
}

extension ConversationOperation {
    @MainActor fileprivate static func live(
        confirm: Confirm? = nil, run: @escaping @MainActor () async throws -> String
    ) -> Self {
        Self(confirm: confirm) {
            do {
                let id = try await run()
                return ConversationReceipt(threadID: id)
            } catch LocalSetupError.trustRequired {
                throw ConversationFailure.trustRequired
            } catch LocalSetupError.conversationAccessUnsupported {
                throw ConversationFailure.unsupported
            } catch ServiceFailure.changed {
                throw ConversationFailure.changed
            } catch ServiceFailure.denied, LilCodeAPI.Failure.server(401, _, _),
                LilCodeAPI.Failure.server(403, _, _)
            {
                throw ConversationFailure.denied
            } catch LilCodeAPI.Failure.server(409, _, _) {
                throw ConversationFailure.conflict
            }
        }
    }
}
