import Dependencies
import Foundation
import Synchronization

/// Process-local sample data. Each reader sees a snapshot taken at read start.
final class MockUpdates: UpdateClient {
    private let clock: any Clock<Duration>

    init() {
        @Dependency(\.continuousClock) var clock
        self.clock = clock
    }

    private struct Sample {
        var snapshot = WorkspaceSnapshot()
        var listeners: [UUID: @Sendable (UpdateSignal) -> Void] = [:]
    }
    private let samples = Mutex<[UpdateScope: Sample]>([:])

    func subscribe(_ scope: UpdateScope, receive: @escaping @Sendable (UpdateSignal) -> Void) -> CancelUpdate {
        let id = UUID()
        samples.withLock { $0[scope, default: Sample()].listeners[id] = receive }
        receive(.ready)
        return { [weak self] in
            self?.samples.withLock { $0[scope]?.listeners[id] = nil }
        }
    }

    func read(_ scope: UpdateScope, finish: @escaping @Sendable (WorkspaceSnapshot?) -> Void) -> CancelUpdate {
        let snapshot = samples.withLock { $0[scope]?.snapshot ?? WorkspaceSnapshot() }
        let task = Task.detached { if !Task.isCancelled { finish(snapshot) } }
        return { task.cancel() }
    }

    func reconnect(_ retry: @escaping @Sendable () -> Void) -> CancelUpdate {
        let task = Task.detached { [clock] in
            try await clock.sleep(for: .seconds(1))
            if !Task.isCancelled { retry() }
        }
        return { task.cancel() }
    }

    func publish(_ update: ThreadUpdate, in scope: UpdateScope, replacing revision: UInt64) -> UInt64? {
        guard UpdateScope(update.identity, grant: scope.grant) == scope else { return nil }
        let (accepted, listeners) = samples.withLock { samples -> (UInt64?, [@Sendable (UpdateSignal) -> Void]) in
            let current = samples[scope]?.snapshot.threads[update.id]?.revision ?? 0
            let accepted = revision == current
            if accepted { samples[scope, default: Sample()].snapshot.put(update) }
            let value = samples[scope, default: Sample()]
            return (accepted ? value.snapshot.revision : nil, Array(value.listeners.values))
        }
        for listener in listeners { listener(.changed) }
        return accepted
    }
}
