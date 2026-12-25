import Foundation

/// One feed and one latest snapshot per authorization scope. Window owners
/// subscribe to this registry, never to another window's editor or selection.
@MainActor final class MockWorkspace {
    private final class Channel {
        var feed: UpdateFeed?
        var value = UpdateState()
        var observers: [UUID: (UpdateState) -> Void] = [:]
    }

    private struct RunKey: Hashable {
        let scope: UpdateScope
        let thread: UUID
    }

    private let runs = TurnStreams<RunKey>()
    private let client: any UpdateClient
    private let conversations: any ConversationSamples
    private let history: [Conversation]
    private var channels: [UpdateScope: Channel] = [:]

    let preferences: DisplayPreferences

    init(
        client: any UpdateClient = MockUpdates(), conversations: any ConversationSamples = MockClient(),
        preferences: DisplayPreferences = .init()
    ) {
        self.preferences = preferences
        self.client = client
        self.conversations = conversations
        history = conversations.history
    }

    func makeModel(grant: String) -> ConversationModel {
        ConversationModel(
            client: conversations, history: history, updates: WindowUpdates(workspace: self, grant: grant))
    }

    fileprivate func open(_ scope: UpdateScope, receive: @escaping (UpdateState) -> Void) -> @MainActor () -> Void
    {
        let channel = channels[scope] ?? Channel()
        let id = UUID()
        channel.observers[id] = receive
        if channel.feed == nil {
            channels[scope] = channel
            channel.feed = UpdateFeed(scope: scope, client: client) { [weak channel] value in
                guard let channel else { return }
                channel.value = value
                for key in channel.observers.keys { channel.observers[key]?(value) }
            }
            channel.feed?.send(.open)
        }
        receive(channel.value)
        return { [weak self, weak channel] in
            guard let channel else { return }
            channel.observers[id] = nil
            if channel.observers.isEmpty {
                self?.channels[scope] = nil
                channel.feed?.send(.close)
            }
        }
    }

    fileprivate func seed(_ scope: UpdateScope) -> [Conversation] {
        history.filter { UpdateScope($0.draft.identity, grant: scope.grant) == scope }
    }

    /// The sender chooses the reply source. Start it only after winning the
    /// revision check. Its lifetime then belongs to the shared workspace.
    fileprivate func publish(
        _ thread: Conversation, events: @MainActor () -> AsyncStream<Event>?, scope: UpdateScope,
        replacing version: UInt64
    ) -> UInt64? {
        guard let revision = client.publish(ThreadUpdate(thread), in: scope, replacing: version) else {
            return nil
        }
        let key = RunKey(scope: scope, thread: thread.id)
        guard let events = events() else {
            runs.cancel(key)
            return revision
        }
        var current = thread
        var latest = revision
        runs.start(key, events: events) { [client] event in
            let result = current.apply(event)
            guard let version = client.publish(ThreadUpdate(current), in: scope, replacing: latest) else {
                return .ended
            }
            latest = version
            return result
        }
        return revision
    }
}

@MainActor final class WindowUpdates {
    /// The window keeps its own drafts, pinning, read state and last applied
    /// versions together. Switching endpoints restores only that endpoint's rows.
    private struct Projection {
        var threads: [Conversation]
        var versions: [UUID: UInt64]
    }

    private let workspace: MockWorkspace
    private(set) var scope: UpdateScope
    private var inactive: [UpdateScope: Projection] = [:]
    private var versions: [UUID: UInt64] = [:]
    private var unsubscribe: (@MainActor () -> Void)?
    private(set) var value = UpdateState()

    init(workspace: MockWorkspace, grant: String) {
        self.workspace = workspace
        scope = UpdateScope(Draft().identity, grant: grant)
    }

    deinit {
        if let unsubscribe { Task { @MainActor in unsubscribe() } }
    }

    func switchScope(to identity: Identity, saving threads: [Conversation]) -> [Conversation]? {
        let next = UpdateScope(identity, grant: scope.grant)
        guard next != scope else { return nil }
        close()
        inactive[scope] = Projection(threads: threads, versions: versions)
        scope = next
        let cached = inactive.removeValue(forKey: next)
        versions = cached?.versions ?? [:]
        return cached?.threads ?? workspace.seed(next)
    }

    func observe(connected: Bool, apply: @escaping ([ThreadUpdate]) -> Void) {
        guard connected else {
            close()
            return
        }
        guard unsubscribe == nil else { return }
        let next = scope
        unsubscribe = workspace.open(next) { [weak self] state in
            guard let self, scope == next else { return }
            value = state
            guard let snapshot = state.snapshot else { return }
            let updates = snapshot.threads.values.filter {
                $0.revision > versions[$0.value.id, default: 0]
                    && UpdateScope($0.value.identity, grant: next.grant) == next
            }.sorted { $0.revision < $1.revision }
            guard !updates.isEmpty else { return }
            for update in updates { versions[update.value.id] = update.revision }
            apply(updates.map(\.value))
        }
    }

    func publish(_ thread: Conversation, events: @MainActor () -> AsyncStream<Event>?) -> Bool {
        guard
            let revision = workspace.publish(
                thread, events: events, scope: scope, replacing: versions[thread.id] ?? 0)
        else { return false }
        versions[thread.id] = revision
        return true
    }

    func close() {
        unsubscribe?()
        unsubscribe = nil
        value = UpdateState()
    }
}
