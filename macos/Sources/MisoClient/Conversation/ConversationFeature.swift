import Foundation

package struct WindowNotice: Equatable {
    package let text: String
    package let action: ConnectedState.Recovery?

    package init(_ text: String, _ action: ConnectedState.Recovery? = nil) {
        self.text = text
        self.action = action
    }
}

/// The single command owner for one editor. A request lasts until its receipt.
/// The turn itself may continue in a stream or in the shared workspace feed.
@MainActor package final class ConversationFeature {
    private struct Submission {
        let drafts: WindowDrafts
        let draft: SavedDraft
        let id: String?
        let navigation: UInt64
    }

    private(set) var client: ConversationClient?
    private weak var editor: ConversationModel?
    private let streams = TurnStreams<UUID>()
    private var drafts: WindowDrafts?
    private var action: Task<Void, Never>?
    private var review: UUID?
    private var navigation: UInt64 = 0
    package var busy: Bool { action != nil || reviewOpen }
    package var reviewOpen: Bool { review != nil }
    package var notice: WindowNotice?
    package var changed: () -> Void = {}
    package var selected: (String) -> Void = { _ in }
    package var composing: () -> Bool = { false }

    init(editor: ConversationModel) {
        self.editor = editor
    }

    deinit { action?.cancel() }

    /// A workspace change also replaces the writer and its request history.
    package func bind(_ client: ConversationClient, drafts: WindowDrafts) {
        retireClient()
        self.drafts = drafts
        self.client = client
    }

    /// Swap transport in the same workspace. Pending request IDs and the
    /// durable writer stay with the editor.
    package func replaceClient(_ client: ConversationClient) {
        let needsRefresh = busy || notice != nil
        retireClient()
        self.client = client
        if needsRefresh { changed() }
    }

    package func disconnect() {
        retireClient()
        drafts = nil
    }

    private func retireClient() {
        navigation &+= 1
        review = nil
        action?.cancel()
        action = nil
        let retired = streams.cancelAll()
        client = nil
        notice = nil
        for id in retired {
            var position: Int?
            _ = editor?.receive(.failed("Connection interrupted"), for: id, position: &position)
        }
    }

    package func navigated() {
        navigation &+= 1
        notice = nil
    }

    package func finishRequest() async {
        await action?.value
    }

    func perform(_ context: TurnContext) {
        guard let editor, let client, !busy else { return }
        let id = context.threadID
        if let drafts {
            guard drafts.value.selected == id else { return }
        } else if editor.connection != nil {
            return
        }
        func prepare(_ action: ConversationRequest.Action) throws -> ConversationOperation {
            try client.prepare(.init(threadID: id, action: action, owner: drafts.map(ObjectIdentifier.init)))
        }
        let operation: ConversationOperation
        var submission: Submission?
        do {
            switch context.intent {
            case .send, .retryPending, .retryFailed:
                let editor: WindowDrafts
                if case .retryFailed = context.intent {
                    editor = context.memoryEditor()
                } else {
                    editor = drafts ?? context.memoryEditor()
                }
                guard let original = editor.input(id), original.matchesInput(SavedDraft(context.input.input))
                else { return }
                if case .retryPending = context.intent {
                    guard original.requestID != nil else { return }
                } else if original.requestID != nil {
                    return
                }
                guard
                    let prepared = try editor.beginSubmission(
                        in: id, initialModel: context.initialModel, headTurnID: context.headTurnID,
                        prepare: { try prepare(.submit($0)) })
                else { return }
                operation = prepared.request
                submission = Submission(drafts: editor, draft: prepared.draft, id: id, navigation: navigation)
            case .stop:
                operation = try prepare(.stop)
            case .respond(let approval, let allow):
                operation = try prepare(
                    .decide(
                        approval: approval.serverID ?? approval.id.uuidString,
                        details: approval.details ?? approval.action, allow: allow))
            }
        } catch {
            fail(error, submitted: nil)
            changed()
            return
        }
        notice = nil
        if let confirm = operation.confirm {
            let token = UUID()
            let scope = editor.connection?.state.editorScope
            review = token
            changed()
            confirm { [weak self, weak editor] accepted in
                guard let self, review == token else { return }
                review = nil
                guard accepted, let editor, !editor.browsing, editor.connection?.state.locked != true,
                    editor.connection?.state.editorScope == scope, editor.selected == context.current?.id,
                    case .respond(let approval, _) = context.intent, editor.current?.phase == .waiting(approval)
                else {
                    changed()
                    return
                }
                execute(operation.work, for: context, submission: submission)
            }
        } else {
            execute(operation.work, for: context, submission: submission)
        }
    }

    package func retrySave() {
        guard !busy, let drafts, drafts.problem else { return }
        notice = nil
        run { try await drafts.flush() }
    }

    private func execute(_ work: ConversationOperation.Work, for context: TurnContext, submission: Submission?) {
        let send: @MainActor () async throws -> ConversationReceipt
        switch work {
        case .immediate(let perform):
            guard submission?.drafts.persistent == true else {
                do {
                    try accept(perform(context), submission: submission)
                } catch {
                    fail(error, submitted: submission)
                }
                changed()
                return
            }
            send = { try perform(context) }
        case .deferred(let perform):
            send = perform
        }

        run { [weak self] in
            try await submission?.drafts.flush()
            try Task.checkCancellation()
            let receipt: ConversationReceipt
            do {
                receipt = try await send()
            } catch ConversationFailure.staleTurn {
                try Task.checkCancellation()
                self?.fail(ConversationFailure.staleTurn, submitted: submission)
                try await submission?.drafts.flush()
                return
            }
            try Task.checkCancellation()
            try self?.accept(receipt, submission: submission)
            try await submission?.drafts.flush()
        }
    }

    private func run(_ operation: @escaping @MainActor () async throws -> Void) {
        guard let client else { return }
        action = Task { [weak self] in
            do {
                try Task.checkCancellation()
                try await operation()
            } catch {
                if !Task.isCancelled { self?.fail(error, submitted: nil) }
            }
            guard let self, !Task.isCancelled else { return }
            action = nil
            changed()
            await client.refresh()
        }
        changed()
    }

    private func accept(_ receipt: ConversationReceipt, submission: Submission?) throws {
        guard !receipt.threadID.isEmpty else { throw ConversationFailure.changed }
        if let expected = submission?.id, !expected.utf8.elementsEqual(receipt.threadID.utf8) {
            throw ConversationFailure.changed
        }
        switch receipt.update {
        case .workspace:
            // The workspace feed owns the transcript, including other windows' changes.
            break
        case .row(let row):
            editor?.connection?.replace(row)
        case .stream(let thread, let events, let newMessage):
            let id = thread.id
            if let updates = editor?.updates {
                guard updates.publish(thread, events: events) else { throw ConversationFailure.staleTurn }
            } else if let events = events() {
                var position: Int?
                streams.start(id, events: events) { [weak editor] event in
                    editor?.receive(event, for: id, position: &position) ?? .ended
                }
            } else {
                streams.cancel(id)
            }
            editor?.accept(thread, newMessage: newMessage)
        }
        guard let submission,
            submission.drafts.acknowledge(submission.draft, in: submission.id),
            submission.navigation == navigation, !composing()
        else { return }
        selected(receipt.threadID)
    }

    private func fail(_ error: Error, submitted: Submission?) {
        switch error {
        case ConversationFailure.staleTurn:
            if let submitted, submitted.drafts.rejectStale(submitted.draft, in: submitted.id) {
                editor?.clearStaleAccess(in: submitted.id)
            }
            notice = WindowNotice("New messages arrived · Review the conversation before sending", .refresh)
        case ConversationFailure.invalid:
            notice = WindowNotice("Check the message length, access and branch before sending.")
        case ConversationFailure.trustRequired:
            notice = WindowNotice("Project changed · Add the folder again on New Thread")
        case ConversationFailure.unsupported:
            notice = WindowNotice("This server needs an update · Review setup", .setup)
        case ConversationFailure.changed:
            notice = WindowNotice("The request changed · Refresh", .refresh)
        case ConversationFailure.denied:
            notice = WindowNotice("Access denied · Check your account", .setup)
        case ConversationFailure.conflict:
            notice = WindowNotice("The server state changed · Refresh", .refresh)
        default:
            if drafts?.input(drafts?.value.selected)?.requestID == nil {
                notice = WindowNotice("Couldn’t confirm the result · Refresh", .refresh)
            }
        }
    }
}

extension TurnContext {
    /// Sample editors already keep the draft on the conversation. A retry of
    /// a completed failure must also leave the next draft entirely untouched.
    @MainActor fileprivate func memoryEditor() -> WindowDrafts {
        let draft = SavedDraft(input.input)
        let value = threadID.map { SavedWindow(selected: $0, threads: [$0: draft]) } ?? SavedWindow(fresh: draft)
        return WindowDrafts(value, writer: .memory)
    }
}
