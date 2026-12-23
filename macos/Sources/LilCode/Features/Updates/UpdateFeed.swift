import Foundation
import Synchronization

typealias CancelUpdate = @Sendable () -> Void

protocol UpdateClient: Sendable {
    func subscribe(_ scope: UpdateScope, receive: @escaping @Sendable (UpdateSignal) -> Void) -> CancelUpdate
    func read(_ scope: UpdateScope, finish: @escaping @Sendable (WorkspaceSnapshot?) -> Void) -> CancelUpdate
    func reconnect(_ retry: @escaping @Sendable () -> Void) -> CancelUpdate
    func publish(_ update: ThreadUpdate, in scope: UpdateScope, replacing revision: UInt64) -> UInt64?
}

/// Transports may call back synchronously, concurrently, or during cancellation.
/// Never hold the lock while starting, cancelling, or delivering an effect.
final class UpdateFeed: Sendable {
    private struct Runtime {
        var state = UpdateState()
        var cancel: [Int: CancelUpdate] = [:]
        var deliveryPending = false
    }
    private let runtime = Mutex(Runtime())
    private let client: any UpdateClient
    private let scope: UpdateScope
    private let receive: @MainActor @Sendable (UpdateState) -> Void

    init(
        scope: UpdateScope, client: any UpdateClient, receive: @escaping @MainActor @Sendable (UpdateState) -> Void
    ) {
        self.scope = scope
        self.client = client
        self.receive = receive
    }

    func send(_ action: UpdateState.Action) {
        let effects = runtime.withLock { runtime in
            let effects = runtime.state.reduce(action)
            switch action {
            case .read(let id, _), .retry(let id): runtime.cancel[id] = nil
            default: break
            }
            return effects
        }
        for effect in effects {
            switch effect {
            case .subscribe(let id):
                start(id) { client.subscribe(scope) { [weak self] in self?.send(.signal(id, $0)) } }
            case .read(let id):
                start(id) { client.read(scope) { [weak self] in self?.send(.read(id, $0)) } }
            case .retry(let id):
                start(id) { client.reconnect { [weak self] in self?.send(.retry(id)) } }
            case .cancel(let id):
                let cancel = runtime.withLock { $0.cancel.removeValue(forKey: id) }
                cancel?()
            case .deliver:
                scheduleDelivery()
            }
        }
    }

    private func start(_ id: Int, _ operation: () -> CancelUpdate) {
        guard runtime.withLock({ $0.state.active(id) }) else { return }
        let cancel = operation()
        let active = runtime.withLock { runtime in
            guard runtime.state.active(id) else { return false }
            runtime.cancel[id] = cancel
            return true
        }
        if !active { cancel() }
    }

    /// Only schedule the latest state on the UI thread. A burst of event
    /// callbacks never creates a queue of main-actor tasks for those events.
    private func scheduleDelivery() {
        let schedule = runtime.withLock { runtime in
            guard !runtime.deliveryPending, runtime.state.phase != .closed else { return false }
            runtime.deliveryPending = true
            return true
        }
        guard schedule else { return }
        Task { @MainActor [weak self] in
            guard let self else { return }
            let value = runtime.withLock { runtime in
                runtime.deliveryPending = false
                return runtime.state
            }
            if value.phase != .closed { receive(value) }
        }
    }
}
