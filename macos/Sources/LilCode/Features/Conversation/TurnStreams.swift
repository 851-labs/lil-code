/// A window can own a private stream or share one through its workspace.
/// Replacement cancels the old task before it can consume another buffered
/// event or finish a newer turn with the same key.
@MainActor final class TurnStreams<Key: Hashable & Sendable> {
    private var tasks: [Key: Task<Void, Never>] = [:]

    deinit {
        for task in tasks.values { task.cancel() }
    }

    func cancel(_ key: Key) {
        tasks.removeValue(forKey: key)?.cancel()
    }

    func cancelAll() -> [Key] {
        let keys = Array(tasks.keys)
        for task in tasks.values { task.cancel() }
        tasks.removeAll()
        return keys
    }

    func start(
        _ key: Key, events: AsyncStream<Event>,
        receive: @escaping @MainActor (Event) -> Conversation.Change
    ) {
        cancel(key)
        tasks[key] = Task { [weak self] in
            defer { if !Task.isCancelled { self?.tasks[key] = nil } }
            for await event in events {
                guard !Task.isCancelled, receive(event) != .ended else { return }
            }
            guard !Task.isCancelled else { return }
            _ = receive(.finished)
        }
    }
}
