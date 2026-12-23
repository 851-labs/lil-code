import Dependencies
import Foundation
import Observation

/// Construct one writer for a verified scope, or supply a private sample or test store.
package struct DraftWriter: Sendable {
    let save: @Sendable (SavedWindow) async throws -> Void
    let flush: @Sendable () async throws -> Void

    package init(
        save: @escaping @Sendable (SavedWindow) async throws -> Void,
        flush: @escaping @Sendable () async throws -> Void
    ) {
        self.save = save
        self.flush = flush
    }
}

extension ConnectedState.Input {
    /// An existing thread keeps its original worktree when access is removed.
    package func isAllowed(in thread: String?, hasProject: Bool, canApprove: Bool) -> Bool {
        (hasProject || (access == .none && !worktree))
            && (access != .ask || canApprove)
            && (thread != nil || !worktree || access != .none)
    }
}

/// A single editor owns its unsent text and outstanding requests. Only the
/// save indicator is observed. AppKit already displays each text edit.
@MainActor @Observable package final class WindowDrafts {
    @ObservationIgnored @Dependency(\.continuousClock) private var clock
    @ObservationIgnored @Dependency(\.uuid) private var requestID
    private let writer: DraftWriter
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
        guard value.selected == id, input.isAllowed(in: id, hasProject: hasProject, canApprove: canApprove)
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
            !draft.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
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
        let version = revision
        let task = Task { [writer, value, previous = writing] in
            _ = await previous?.result
            try await writer.save(value)
            if flushing { try await writer.flush() }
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
