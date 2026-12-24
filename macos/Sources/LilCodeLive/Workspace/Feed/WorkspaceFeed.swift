import Dependencies
import Foundation
import LilCodeSDK

/// One feed per authorized scope. Windows contribute the IDs they need.
/// Coalesce hints and assemble pages before delivering to the main actor.
package actor WorkspaceFeed {
    private struct Observer {
        let id = UUID()
        let output: AsyncStream<WorkspaceView>.Continuation
        var selected: String?
    }

    private let source: FeedSource
    @Dependency(\.continuousClock) private var clock
    private var observers: [UUID: Observer] = [:]
    private var view = WorkspaceView()
    private var closed = false
    private var connected = false
    private var listening: Task<Void, Never>?
    private var reading: Task<Void, Never>?
    private var retryDelay = Duration.milliseconds(250)
    private var dirty = false
    private var olderPages: [String: UInt64] = [:]

    package init(
        api: LilCodeAPI, access: LilCodeAPI.ClientAccess, methods: [LilCodeAPI.Method],
        accountID: String, projectID: String?, ownerID: String
    ) {
        source = FeedSource(
            api: api, access: access, methods: methods, accountID: accountID, projectID: projectID,
            ownerID: ownerID)
        if let issue = source.issue { view.phase = issue }
    }

    deinit {
        listening?.cancel()
        reading?.cancel()
        for observer in observers.values { observer.output.finish() }
    }

    /// Cancel the consuming task when leaving a scope, even if the same window
    /// immediately reopens. Its termination can only remove this subscription.
    package func observe(window: UUID, selected: String? = nil) -> AsyncStream<WorkspaceView> {
        let (stream, output) = AsyncStream<WorkspaceView>.makeStream(bufferingPolicy: .bufferingNewest(1))
        guard !closed else {
            output.finish()
            return stream
        }

        let observer = Observer(output: output, selected: selected)
        let subscription = observer.id
        output.onTermination = { [weak self] _ in
            Task { await self?.remove(window: window, subscription: subscription) }
        }
        observers.updateValue(observer, forKey: window)?.output.finish()
        output.yield(view)
        if view.phase != .denied && view.phase != .unsupported {
            if listening == nil {
                listen(after: .zero)
            } else if let selected, view.transcripts[selected] == nil {
                refresh()
            }
        }
        // finish() drains buffered elements. Recheck membership at the point
        // of consumption so a late iterator cannot read a detached scope.
        return AsyncStream(unfolding: { [weak self] in
            var pending = stream.makeAsyncIterator()
            guard let next = await pending.next(), !Task.isCancelled,
                await self?.observed(window: window, subscription: subscription) == true
            else { return nil }
            return next
        })
    }

    private func observed(window: UUID, subscription: UUID) -> Bool {
        observers[window]?.id == subscription
    }

    package func select(window: UUID, threadID: String?) {
        guard let observer = observers[window], observer.selected != threadID else { return }
        observers[window]?.selected = threadID
        guard threadID != nil, connected else { return }
        // Skip the invalidation debounce on a click. Retain a single
        // in-flight read shared by all observers.
        dirty = true
        if reading == nil { scheduleRead(after: .zero) }
    }

    package func older(threadID: String) {
        guard observers.values.contains(where: { $0.selected == threadID }),
            let cursor = view.transcripts[threadID]?.before, olderPages[threadID] != cursor
        else { return }
        olderPages[threadID] = cursor
        refresh()
    }

    package func refresh() {
        guard connected else { return }
        dirty = true
        if reading == nil { scheduleRead(after: .milliseconds(35)) }
    }

    package func remove(window: UUID) {
        guard let observer = observers.removeValue(forKey: window) else { return }
        observer.output.finish()
        guard observers.isEmpty else { return }
        stop()
        if view.phase != .denied && view.phase != .unsupported {
            view = WorkspaceView(generation: view.generation &+ 1)
            retryDelay = .milliseconds(250)
        }
    }

    private func remove(window: UUID, subscription: UUID) {
        if observed(window: window, subscription: subscription) { remove(window: window) }
    }

    package func close() {
        closed = true
        stop()
        for observer in observers.values { observer.output.finish() }
        observers.removeAll()
        view = WorkspaceView()
    }

    private func stop(keepingPages: Bool = false) {
        connected = false
        listening?.cancel()
        listening = nil
        reading?.cancel()
        reading = nil
        dirty = false
        if !keepingPages { olderPages.removeAll() }
    }

    private func listen(after delay: Duration) {
        listening = Task { [weak self, api = source.api, clock] in
            do {
                if delay > .zero { try await clock.sleep(for: delay) }
                for try await event in try await api.events() {
                    try Task.checkCancellation()
                    await self?.receive(event)
                }
                await self?.failed(.stream, status: nil)
            } catch {
                await self?.failed(.stream, status: error.feedStatus)
            }
        }
    }

    private func receive(_ event: LilCodeAPI.Event) {
        guard !Task.isCancelled else { return }
        switch event {
        case .ready: connected = true
        case .changed(let projectID):
            // A hint without a project invalidates all snapshots. A specific
            // project's changes never refresh a conversation without a project.
            if let projectID, projectID != source.projectID { return }
        }
        refresh()
    }

    /// One timer also owns the in-flight read. Hints before the read are
    /// collapsed into it. A hint during the read schedules one trailing pass.
    private func scheduleRead(after delay: Duration) {
        reading = Task { [weak self, source, clock] in
            do {
                try await clock.sleep(for: delay)
                guard let request = await self?.beginRead() else { return }
                let next = try await source.read(request)
                await self?.received(next, request: request)
            } catch {
                await self?.failed(.read, status: error.feedStatus)
            }
        }
    }

    private func beginRead() -> FeedSource.Request? {
        guard !Task.isCancelled else { return nil }
        dirty = false
        return FeedSource.Request(
            view: view, selected: Set(observers.values.compactMap(\.selected)), older: olderPages)
    }

    private func received(_ next: WorkspaceView, request: FeedSource.Request) {
        guard !Task.isCancelled else { return }
        reading = nil
        retryDelay = .milliseconds(250)
        for id in request.older.keys { olderPages[id] = nil }
        publish(next)
        if dirty { refresh() }
    }

    private enum Operation { case stream, read }

    private func failed(_ operation: Operation, status: Int?) {
        guard !Task.isCancelled else { return }
        let denied = status == 401 || status == 403
        let unsupported = operation == .stream && (status == 404 || status == 405 || status == 501)
        if denied || unsupported {
            stop()
            publish(WorkspaceView(phase: denied ? .denied : .unsupported, status: status))
            return
        }

        var next = view
        next.phase = .retrying
        next.status = status
        next.readFailed = operation == .read
        publish(next)
        if operation == .read {
            scheduleRead(after: backoff())
        } else {
            stop(keepingPages: true)
            listen(after: backoff())
        }
    }

    private func backoff() -> Duration {
        defer { retryDelay = min(.seconds(8), retryDelay * 2) }
        return retryDelay
    }

    private func publish(_ next: WorkspaceView) {
        guard next != view else { return }
        var next = next
        next.generation = view.generation &+ 1
        view = next
        for observer in observers.values { observer.output.yield(next) }
    }
}

extension Error {
    fileprivate var feedStatus: Int? {
        if case .server(let status, _, _) = self as? LilCodeAPI.Failure { return status }
        return nil
    }
}
