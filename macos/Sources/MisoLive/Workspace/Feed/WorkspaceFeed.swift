import Dependencies
import Foundation
import MisoSDK

/// One feed per authorized scope. Windows contribute the IDs they need.
/// Resume only after a whole group has been applied to every open page.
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
    private var workspace: MisoAPI.Workspace?
    private var listening: Task<Void, Never>?
    private var reading: Task<Void, Never>?
    private var retryDelay = Duration.milliseconds(250)
    private var olderPages: [String: UInt64] = [:]

    package init(
        api: MisoAPI, access: MisoAPI.ClientAccess, methods: [MisoAPI.Method],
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
                loadPages()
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
        if let threadID, view.transcripts[threadID] == nil { loadPages() }
    }

    package func older(threadID: String) {
        guard observers.values.contains(where: { $0.selected == threadID }),
            let cursor = view.transcripts[threadID]?.before, olderPages[threadID] != cursor
        else { return }
        olderPages[threadID] = cursor
        loadPages()
    }

    /// Explicit recovery from the window. Writes are followed on the stream.
    package func refresh() {
        guard listening != nil else { return }
        stop()
        listen(after: .zero)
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

    private func stop() {
        listening?.cancel()
        listening = nil
        reading?.cancel()
        reading = nil
        workspace = nil
        olderPages.removeAll()
    }

    private func listen(after delay: Duration, resuming previous: MisoAPI.Workspace? = nil) {
        listening = Task { [weak self, api = source.api, clock] in
            var operation = Operation.read
            do {
                if delay > .zero { try await clock.sleep(for: delay) }
                let snapshot: MisoAPI.Workspace
                if let previous {
                    snapshot = previous
                } else {
                    snapshot = try await api.readWorkspace()
                }
                operation = .connect
                let groups = try await api.events(after: snapshot.cursor)
                try Task.checkCancellation()
                await self?.connected(snapshot, fresh: previous == nil)
                operation = .stream
                for try await group in groups {
                    try Task.checkCancellation()
                    try await self?.receive(group)
                }
                try await self?.waitForPages()
                await self?.failed(.stream, status: nil)
            } catch {
                if error as? MisoAPI.Failure == .invalidResponse { operation = .read }
                if operation == .stream { try? await self?.waitForPages() }
                await self?.failed(operation, status: error.feedStatus)
            }
        }
    }

    private func connected(_ snapshot: MisoAPI.Workspace, fresh: Bool) {
        guard !Task.isCancelled else { return }
        workspace = snapshot
        if fresh {
            loadPages(from: source.project(snapshot, onto: WorkspaceView()), fresh: true)
        } else {
            loadPages()
        }
    }

    private var selected: Set<String> { Set(observers.values.compactMap(\.selected)) }

    /// Hold the iterator while opening a page. Its snapshot may already
    /// include queued changes, but a late read can never overwrite newer text.
    private func waitForPages() async throws {
        while let reading {
            try Task.checkCancellation()
            await reading.value
        }
        try Task.checkCancellation()
    }

    private func receive(_ group: MisoAPI.ChangeGroup) async throws {
        try await waitForPages()
        guard let updated = try workspace?.applying(group), case .saved(_, let changes) = group else {
            refresh()
            return
        }
        var next = view
        if changes.contains(where: \.affectsCatalog) {
            next = source.project(updated, onto: view)
        }
        var finished = Set<String>()
        for (id, history) in next.transcripts {
            let result = try history.applying(changes)
            if history.thread.isActive && !result.thread.isActive { finished.insert(id) }
            next.transcripts[id] = result
        }
        workspace = updated
        retryDelay = .milliseconds(250)
        publish(next)
        if !finished.isEmpty || needsPage { loadPages(finished: finished) }
    }

    private var needsPage: Bool {
        let missing = selected.subtracting(view.transcripts.keys)
        return !olderPages.isEmpty || (!missing.isEmpty && view.threads.contains { missing.contains($0.threadID) })
    }

    private func loadPages(from initial: WorkspaceView? = nil, fresh: Bool = false, finished: Set<String> = []) {
        guard workspace != nil, reading == nil else { return }
        let request = FeedSource.Request(
            view: initial ?? view, fresh: fresh, previous: view.transcripts, finished: finished,
            selected: selected, older: olderPages)
        reading = Task { [weak self, source] in
            do {
                let next = try await source.read(request)
                await self?.received(next, request: request)
            } catch {
                await self?.failed(.read, status: error.feedStatus)
            }
        }
    }

    private func received(_ next: WorkspaceView, request: FeedSource.Request) {
        guard !Task.isCancelled else { return }
        reading = nil
        retryDelay = .milliseconds(250)
        for id in request.older.keys { olderPages[id] = nil }
        publish(next)
        if needsPage { loadPages() }
    }

    private enum Operation { case connect, stream, read }

    private func failed(_ operation: Operation, status: Int?) {
        guard !Task.isCancelled else { return }
        let denied = status == 401 || status == 403
        let unsupported = operation == .connect && (status == 404 || status == 405 || status == 501)
        if denied || unsupported {
            stop()
            publish(WorkspaceView(phase: denied ? .denied : .unsupported, status: status))
            return
        }
        let resume = operation == .stream ? workspace : nil
        stop()
        var next = view
        next.phase = .retrying
        next.status = status
        next.readFailed = operation == .read
        publish(next)
        listen(after: backoff(), resuming: resume)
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
        if case .server(let status, _, _) = self as? MisoAPI.Failure { return status }
        return nil
    }
}
