import Dependencies
import Foundation
import LilCodeClient

/// One main-actor owner per mounted editor. Disk I/O is isolated in DraftStore.
@MainActor final class WindowDrafts {
    @Dependency(\.continuousClock) private var clock
    private let store: DraftStore
    private let scope: DraftScope
    private(set) var value: SavedWindow
    private(set) var revision: UInt64 = 0
    private(set) var problem = false
    private var debounce: Task<Void, Never>?
    var onError: () -> Void = {}

    init(_ restored: SavedWindow, store: DraftStore, scope: DraftScope) {
        value = restored
        self.store = store
        self.scope = scope
    }

    func select(_ id: String?) {
        guard value.selected != id else { return }
        value = value.forRecovery
        value.selected = id
        changed()
    }

    func input(_ id: String?) -> SavedDraft? {
        guard let id else { return value.fresh }
        return value.threads[id]
    }

    func edit(_ draft: SavedDraft, in id: String?) {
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

    func acknowledge(_ submitted: SavedDraft, in id: String?) -> Bool {
        guard value.acknowledge(submitted, threadID: id) else { return false }
        if let id { value.threads[id] = nil }
        changed()
        return true
    }

    private func changed() {
        revision &+= 1
        debounce?.cancel()
        debounce = Task { [weak self, clock] in
            do {
                try await clock.sleep(for: .milliseconds(250))
                try await self?.write()
            } catch is CancellationError {
            } catch { self?.failed() }
        }
    }

    private func failed() {
        problem = true
        onError()
    }

    private func write() async throws {
        let version = revision
        try Task.checkCancellation()
        try await store.save(value, for: scope)
        if version == revision {
            let recovered = problem
            problem = false
            if recovered { onError() }
        }
    }

    /// Caller locks new edits before a quit or update. A mutation can race
    /// further typing, so never clear newer input when its receipt arrives.
    func flush() async throws {
        debounce?.cancel()
        debounce = nil
        do {
            try await write()
            try await store.flush()
        } catch {
            failed()
            throw error
        }
    }
}
