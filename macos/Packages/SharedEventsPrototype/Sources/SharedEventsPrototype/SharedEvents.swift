import Foundation

typealias Cancel = @MainActor () -> Void

enum StreamSignal { case ready, changed, disconnected }

/// A transport installs its listener before sending .ready. Invalidations
/// request a full snapshot, so no event payloads need to be queued.
@MainActor protocol EventClient {
    func subscribe(_ scope: StreamScope, receive: @escaping @MainActor (StreamSignal) -> Void) -> Cancel
    func read(_ scope: StreamScope, completion: @escaping @MainActor (Snapshot?) -> Void) -> Cancel
}

@MainActor final class SharedEvents {
    typealias ScheduleRetry = (@escaping @MainActor () -> Void) -> Cancel

    private let client: any EventClient
    private let scheduleRetry: ScheduleRetry
    private var feeds: [StreamScope: Feed] = [:]

    init(client: any EventClient, scheduleRetry: @escaping ScheduleRetry) {
        self.client = client
        self.scheduleRetry = scheduleRetry
    }

    func open(_ scope: StreamScope, render: @escaping (AgentListState) -> Void) -> AgentWindow {
        let existing = feeds[scope]
        let feed = existing ?? Feed(scope: scope, client: client, scheduleRetry: scheduleRetry)
        feeds[scope] = feed
        let window = AgentWindow(render: render)
        let id = ObjectIdentifier(window)
        window.onClose = { [weak self, weak feed] in
            guard let feed else { return }
            feed.windows[id] = nil
            if feed.windows.isEmpty {
                self?.feeds[scope] = nil
                feed.stop()
            }
        }
        feed.windows[id] = window
        window.show(feed.state)
        if existing == nil { feed.connect() }
        return window
    }
}

@MainActor private final class Feed {
    let scope: StreamScope
    let client: any EventClient
    let scheduleRetry: SharedEvents.ScheduleRetry
    var windows: [ObjectIdentifier: AgentWindow] = [:]
    private(set) var state = FeedState()
    private let subscription = OperationSlot()
    private let retry = OperationSlot()
    private let read = OperationSlot()
    private var dirty = false

    init(scope: StreamScope, client: any EventClient, scheduleRetry: @escaping SharedEvents.ScheduleRetry) {
        self.scope = scope
        self.client = client
        self.scheduleRetry = scheduleRetry
    }

    func connect() {
        subscription.start(
            { client.subscribe(scope, receive: $0) },
            receive: { [weak self] signal in self?.receive(signal) }
        )
    }

    private func receive(_ signal: StreamSignal) {
        switch signal {
        case .ready:
            guard state.phase == .connecting || state.phase == .reconnecting else { return }
            publish(FeedState(phase: .online, snapshot: state.snapshot))
            refresh()
        case .changed:
            if state.phase == .online || state.phase == .readFailed { refresh() }
        case .disconnected:
            stop()
            publish(FeedState(phase: .reconnecting, snapshot: state.snapshot))
            guard !windows.isEmpty else { return }
            retry.start(
                { fire in scheduleRetry { fire(()) } },
                receive: { [weak self] _ in
                    self?.retry.stop()
                    self?.connect()
                })
        }
    }

    private func refresh() {
        guard !windows.isEmpty else { return }
        if read.active {
            dirty = true
            return
        }
        read.start(
            { client.read(scope, completion: $0) },
            receive: { [weak self] result in self?.finish(result) })
    }

    private func finish(_ result: Snapshot?) {
        read.stop()
        let again = dirty
        dirty = false
        if let result {
            // An unchanged snapshot can still end a read failure. Never
            // replace cached data with an older or duplicate revision.
            if let current = state.snapshot, current.revision == result.revision {
                publish(FeedState(phase: .online, snapshot: current))
            } else if state.snapshot.map({ result.revision > $0.revision }) ?? true {
                publish(FeedState(phase: .online, snapshot: result))
            }
        } else {
            publish(FeedState(phase: .readFailed, snapshot: state.snapshot))
        }
        if again, !read.active, state.phase == .online || state.phase == .readFailed { refresh() }
    }

    private func publish(_ next: FeedState) {
        guard next != state else { return }
        state = next
        for window in windows.values { window.send(.update(next)) }
    }

    func stop() {
        dirty = false
        subscription.stop()
        read.stop()
        retry.stop()
    }
}

/// Invalidate ownership before cancelling. A late completion (even one
/// delivered during cancellation) cannot finish a replacement operation.
@MainActor private final class OperationSlot {
    private var id: UUID?
    private var cancel: Cancel?
    var active: Bool { id != nil }

    func start<Value>(
        _ begin: (@escaping @MainActor (Value) -> Void) -> Cancel,
        receive: @escaping @MainActor (Value) -> Void
    ) {
        precondition(!active)
        let token = UUID()
        id = token
        let cleanup = begin { [weak self] value in
            if self?.id == token { receive(value) }
        }
        // Preview clients can deliver a result before returning their handle.
        if id == token { cancel = cleanup } else { cleanup() }
    }

    func stop() {
        id = nil
        let cleanup = cancel
        cancel = nil
        cleanup?()
    }
}
