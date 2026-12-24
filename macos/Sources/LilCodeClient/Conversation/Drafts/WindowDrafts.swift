import Dependencies
import Foundation
import Observation

/// Samples keep the current window in memory. A persistent writer is
/// constructed by the owner of a verified workspace or a test fixture.
package enum DraftWriter: Sendable {
    case memory
    case persistent(
        save: @Sendable (SavedWindow) async throws -> Void,
        flush: @Sendable () async throws -> Void)
}

extension ConnectedState.Input {
    /// An existing thread keeps its original worktree when access is removed.
    package func isAllowed(isReply: Bool, hasProject: Bool, canApprove: Bool) -> Bool {
        (hasProject || (access == .none && !worktree))
            && (access != .ask || canApprove)
            && (isReply || !worktree || access != .none)
    }
}

/// A single editor owns its unsent text and outstanding requests. Only the
/// save indicator is observed. AppKit already displays each text edit.
@MainActor @Observable package final class WindowDrafts {
    @ObservationIgnored @Dependency(\.continuousClock) private var clock
    @ObservationIgnored @Dependency(\.uuid) private var requestID
    private let writer: DraftWriter
    var persistent: Bool {
        if case .persistent = writer { return true }
        return false
    }
    @ObservationIgnored package private(set) var value: SavedWindow
    @ObservationIgnored package private(set) var revision: UInt64 = 0
    package private(set) var problem = false
    @ObservationIgnored private var debounce: Task<Void, Never>?
    @ObservationIgnored private var writing: Task<Void, Error>?

    package init(_ restored: SavedWindow, writer: DraftWriter) {
        value = restored
        self.writer = writer
    }

    deinit { debounce?.cancel() }

    package func select(_ id: String?) {
        guard value.selected != id else { return }
        value = value.forRecovery
        value.selected = id
        changed()
    }

    package func input(_ id: String?) -> SavedDraft? {
        guard let id else { return value.fresh }
        return value.threads[id]
    }

    @discardableResult
    package func edit(_ input: ConnectedState.Input, in id: String?, hasProject: Bool, canApprove: Bool) -> Bool {
        guard value.selected == id,
            input.isAllowed(isReply: id != nil, hasProject: hasProject, canApprove: canApprove)
        else { return false }
        var next = SavedDraft(input)
        next.preserveRequestID(from: self.input(id))
        replace(next, in: id)
        return true
    }

    package func editWhileConnecting(_ text: String) {
        var draft = value.fresh
        guard draft.requestID == nil else { return }
        draft.text = text
        replace(draft, in: nil)
    }

    /// Build the transport request before recording it. A validation error must
    /// not leave a pending request. A retry keeps its exact model and prior turn.
    package func beginSubmission<Request>(
        in id: String?, initialModel: String?, headTurnID: String?,
        prepare: (SavedDraft) throws -> Request
    ) rethrows -> (draft: SavedDraft, request: Request)? {
        guard value.selected == id, var draft = input(id),
            Draft.hasMessage(draft.text)
        else { return nil }
        if draft.requestID == nil {
            draft.requestID = requestID().uuidString
            if id == nil { draft.requestModel = initialModel } else { draft.expectedHeadTurnID = headTurnID }
        }
        let request = try prepare(draft)
        replace(draft, in: id)
        return (draft, request)
    }

    package func rejectStale(_ submitted: SavedDraft, in id: String?) -> Bool {
        guard submitted.requestID != nil, input(id) == submitted else { return false }
        var reviewed = submitted
        reviewed.requestID = nil
        reviewed.access = .none
        replace(reviewed, in: id)
        return true
    }

    package func acknowledge(_ submitted: SavedDraft, in id: String?) -> Bool {
        guard value.acknowledge(submitted, threadID: id) else { return false }
        if let id { value.threads[id] = nil }
        changed()
        return true
    }

    private func replace(_ draft: SavedDraft, in id: String?) {
        guard draft != input(id) else { return }
        if let id {
            if draft.text.isEmpty && draft.access == .none && draft.requestID == nil {
                value.threads[id] = nil
            } else {
                value.threads[id] = draft
            }
        } else {
            value.fresh = draft
        }
        changed()
    }

    private func changed() {
        revision &+= 1
        guard case .persistent = writer else { return }
        debounce?.cancel()
        debounce = Task { [weak self, clock] in
            do {
                try await clock.sleep(for: .milliseconds(250))
                try Task.checkCancellation()
                try await self?.write(flushing: false)
            } catch {
                // A cancelled timer has no effect. write reports persistence failures.
            }
        }
    }

    /// A barrier must wait for any save already in progress, even when the
    /// writer suspends. An older completion cannot overwrite a newer snapshot.
    private func write(flushing: Bool) async throws {
        guard case .persistent(let save, let flush) = writer else { return }
        let version = revision
        let task = Task { [value, previous = writing] in
            _ = await previous?.result
            try await save(value)
            if flushing { try await flush() }
        }
        writing = task
        let result = await task.result
        if writing == task {
            writing = nil
            switch result {
            case .success:
                if version == revision { problem = false }
            case .failure: problem = true
            }
        }
        try result.get()
    }

    package func flush() async throws {
        debounce?.cancel()
        debounce = nil
        try Task.checkCancellation()
        try await write(flushing: true)
    }
}
