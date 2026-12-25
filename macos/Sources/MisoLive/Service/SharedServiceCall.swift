import Foundation

/// Windows wait independently for the same authorization. If the last
/// one leaves, cancel only the controller and ignore any late result.
actor SharedServiceCall<Value: Sendable> {
    private var waiters = [UUID: CheckedContinuation<Value, any Error>]()
    private var pending: Task<Void, Never>?
    private var generation = UUID()

    func value(_ operation: @escaping @Sendable () async throws -> Value) async throws -> Value {
        try Task.checkCancellation()
        let id = UUID()
        let result = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                waiters[id] = continuation
                guard pending == nil else { return }
                generation = id
                pending = Task {
                    do {
                        let value = try await operation()
                        finish(id, .success(value))
                    } catch {
                        finish(id, .failure(error))
                    }
                }
            }
        } onCancel: {
            Task { await self.remove(id) }
        }
        try Task.checkCancellation()
        return result
    }

    private func remove(_ id: UUID) {
        guard let waiter = waiters.removeValue(forKey: id) else { return }
        if waiters.isEmpty {
            pending?.cancel()
            pending = nil
        }
        waiter.resume(throwing: CancellationError())
    }

    private func finish(_ id: UUID, _ result: Result<Value, any Error>) {
        guard generation == id else { return }
        pending = nil
        for waiter in waiters.values { waiter.resume(with: result) }
        waiters.removeAll()
    }
}
