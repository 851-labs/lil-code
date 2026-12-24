import AppKit
import Clocks
import Dependencies
import DependenciesTestSupport
import Synchronization
import Testing

@testable import LilCodeClient

/// Retain cancelled callbacks to simulate messages that were already queued.
private final class ControlledUpdates: UpdateClient {
    struct Log: Sendable {
        var scopes: [UpdateScope] = []
        var listeners: [@Sendable (UpdateSignal) -> Void] = []
        var reads: [@Sendable (WorkspaceSnapshot?) -> Void] = []
        var retries: [@Sendable () -> Void] = []
        var cancelledListeners: Set<Int> = []
        var cancelledReads: Set<Int> = []
        var cancelledRetries: Set<Int> = []
        var outstanding: Set<Int> = []
        var peak = 0
    }
    private let log = Mutex(Log())
    var calls: Log { log.withLock { $0 } }

    func subscribe(_ scope: UpdateScope, receive: @escaping @Sendable (UpdateSignal) -> Void) -> CancelUpdate {
        let key = log.withLock { log in
            log.scopes.append(scope)
            log.listeners.append(receive)
            return log.listeners.count - 1
        }
        return { [weak self] in _ = self?.log.withLock { $0.cancelledListeners.insert(key) } }
    }

    func read(_ scope: UpdateScope, finish: @escaping @Sendable (WorkspaceSnapshot?) -> Void) -> CancelUpdate {
        let key = log.withLock { log in
            let key = log.reads.count
            log.reads.append(finish)
            log.outstanding.insert(key)
            log.peak = max(log.peak, log.outstanding.count)
            return key
        }
        return { [weak self] in
            self?.log.withLock { log in
                log.outstanding.remove(key)
                log.cancelledReads.insert(key)
            }
        }
    }

    func complete(_ key: Int, _ value: WorkspaceSnapshot?) {
        let finish = log.withLock { log in
            log.outstanding.remove(key)
            return log.reads[key]
        }
        finish(value)
    }

    func reconnect(_ retry: @escaping @Sendable () -> Void) -> CancelUpdate {
        let key = log.withLock { log in
            log.retries.append(retry)
            return log.retries.count - 1
        }
        return { [weak self] in _ = self?.log.withLock { $0.cancelledRetries.insert(key) } }
    }

    func publish(_ update: ThreadUpdate, in scope: UpdateScope, replacing revision: UInt64) -> UInt64? { nil }
}

@Suite(.dependency(\.continuousClock, ContinuousClock()), .dependency(\.uuid, .incrementing))
@MainActor struct WorkspaceTests {
    private func owner(_ workspace: MockWorkspace, grant: String = "sample") -> Application {
        _ = NSApplication.shared
        let application = Application(workspace: workspace, grant: grant)
        application.prepare(size: .init(width: 1080, height: 720))
        return application
    }

    private func eventually(
        sourceLocation: SourceLocation = #_sourceLocation, _ predicate: () -> Bool
    ) async throws {
        let end = ContinuousClock.now + .seconds(3)
        while !predicate(), ContinuousClock.now < end { try await Task.sleep(for: .milliseconds(3)) }
        try #require(predicate(), sourceLocation: sourceLocation)
    }

    @Test(.dependency(\.continuousClock, TestClock<Duration>()))
    func scriptedReconnectUsesTheInjectedClockEvenAfterLeavingTheCallingTask() async throws {
        @Dependency(\.continuousClock, as: TestClock<Duration>.self) var clock
        let updates = MockUpdates()
        let retries = LockIsolated(0)
        let cancel = updates.reconnect { retries.withValue { $0 += 1 } }
        defer { cancel() }
        let discarded = updates.reconnect { retries.withValue { $0 += 10 } }
        discarded()
        await clock.advance(by: .milliseconds(999))
        #expect(retries.value == 0)
        await clock.advance(by: .milliseconds(1))
        try await eventually { retries.value == 1 }
        try await clock.checkSuspension()
    }

    @Test func aRefusedWriteCannotConsumeInputOrInventAnApprovalOrStop() throws {
        // This client refuses every write as if another window published first.
        let workspace = MockWorkspace(client: ControlledUpdates())
        let model = workspace.makeModel(grant: "sample")
        let count = model.threads.count
        model.draft.text = "Keep this request"
        model.perform(.send)
        #expect(model.selected == nil && model.threads.count == count)
        #expect(model.draft.text == "Keep this request")
        let thread = try #require(model.threads.first { $0.phase == .waiting(MockClient.review) })
        model.perform(.select(thread.id))
        model.draft.text = "Private reply"
        model.perform(.respond(thread.id, MockClient.review, true))
        model.perform(.stop)
        #expect(model.current?.phase == .waiting(MockClient.review))
        #expect(model.current?.entries.count == thread.entries.count)
        #expect(model.draft.text == "Private reply")
        model.closeUpdates()
    }

    @Test func simultaneousSendsKeepTheLosingDraftUntilAnExplicitRetry() async throws {
        let client = ControlledClient()
        client.history = client.fixture.history
        let workspace = MockWorkspace(conversations: client)
        let first = owner(workspace)
        let second = owner(workspace)
        defer {
            first.window.close()
            second.window.close()
        }
        let thread = try #require(first.model.threads.first { $0.phase == .idle })
        for window in [first, second] { window.model.perform(.select(thread.id)) }
        first.model.draft.text = "First request"
        second.model.draft.text = "Second request"
        second.model.perform(.access(.ask))
        #expect(second.model.draft.access == .ask)

        // Both windows act on the same revision before the main actor can deliver an update.
        first.model.perform(.send)
        second.model.perform(.send)
        #expect(first.model.draft.text.isEmpty)
        #expect(second.model.draft.text == "Second request")
        #expect(second.model.current?.entries.count == thread.entries.count)
        try #require(client.calls.map(\.input.text) == ["First request"])
        client.streams[0].finish()
        try await eventually {
            guard let current = second.model.current else { return false }
            return current.phase == .idle && current.entries.contains { $0.block == .prompt("First request") }
        }
        #expect(second.model.draft.text == "Second request" && second.model.draft.access == .none)
        second.model.perform(.access(.readOnly))
        second.model.perform(.send)
        #expect(second.model.draft.text.isEmpty && second.model.draft.access == .none)
        try #require(client.calls.map(\.input.text) == ["First request", "Second request"])
        client.streams[1].finish()
        try await eventually {
            guard let current = first.model.current else { return false }
            return current.phase == .idle && current.entries.contains { $0.block == .prompt("Second request") }
        }
        for window in [first, second] {
            let entries = try #require(window.model.current?.entries)
            #expect(entries.filter { $0.block == .prompt("First request") }.count == 1)
            #expect(entries.filter { $0.block == .prompt("Second request") }.count == 1)
        }
    }

    @Test func aRemoteFailureCannotRetryAnOlderLocalPrompt() async throws {
        let client = ControlledClient()
        let workspace = MockWorkspace(conversations: client)
        let first = workspace.makeModel(grant: "sample")
        let second = workspace.makeModel(grant: "sample")
        second.observeUpdates()
        defer {
            first.closeUpdates()
            second.closeUpdates()
        }
        first.draft.text = "From one"
        first.perform(.send)
        let id = try #require(first.selected)
        try #require(client.streams.count == 1)
        client.streams[0].finish()
        try await eventually {
            first.current?.phase == .idle && second.threads.first { $0.id == id }?.phase == .idle
        }
        first.draft.text = "Private follow-up"
        second.perform(.select(id))
        second.draft.text = "From two"
        second.perform(.send)
        try #require(client.streams.count == 2)
        client.streams[1].yield(.failed("Interrupted"))
        client.streams[1].finish()
        try await eventually {
            first.current?.phase == .failed("Interrupted") && second.current?.phase == .failed("Interrupted")
        }
        #expect(!first.canRetry && second.canRetry)
        first.perform(.retry(id))
        try #require(client.calls.count == 2)
        #expect(first.draft.text == "Private follow-up")
        second.perform(.retry(id))
        try #require(client.calls.count == 3)
        #expect(client.calls[2].input.text == "From two")
        client.streams[2].finish()
        try await eventually { first.current?.phase == .idle && second.current?.phase == .idle }
    }

    @Test func fourWindowsShareOneSubscriptionAndKeepTheirEditors() async throws {
        let client = ControlledUpdates()
        let workspace = MockWorkspace(client: client)
        let owners = (0..<4).map { _ in owner(workspace) }
        defer { for app in owners where app.model.updates != nil { app.window.close() } }
        let ids = owners.enumerated().map { $1.model.threads[$0].id }
        for (i, app) in owners.enumerated() {
            app.model.perform(.select(ids[i]))
            let editor = app.root.composer.editor
            app.window.makeFirstResponder(editor)
            editor.insertText("window \(i)", replacementRange: editor.selectedRange())
            editor.setSelectedRange(.init(location: i, length: 1))
        }
        // Finish pending AppKit focus changes from mounting the four editors
        // before starting a composition in the first one.
        await Task.yield()
        let composing = owners[0].root.composer.editor
        composing.setMarkedText(
            "に", selectedRange: NSRange(location: 1, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(composing.hasMarkedText())
        let drafts = owners.map { $0.model.draft.text }
        let texts = owners.map { $0.root.composer.editor.string }
        let selections = owners.map { $0.root.composer.editor.selectedRange() }
        try #require(client.calls.listeners.count == 1)
        let notify = client.calls.listeners[0]
        notify(.changed)
        #expect(client.calls.reads.isEmpty)
        notify(.ready)
        try #require(client.calls.reads.count == 1)

        let initial = owners[0].model.threads[0]
        let result = await Task.detached {
            var snapshot = WorkspaceSnapshot()
            var thread = initial
            for i in 1...500 {
                thread.entries = [Entry(.reply("sample \(i)"))]
                snapshot.put(ThreadUpdate(thread))
                notify(.changed)
            }
            return snapshot
        }.value
        #expect(client.calls.reads.count == 1)
        #expect(composing.hasMarkedText())
        client.complete(0, WorkspaceSnapshot())
        try #require(client.calls.reads.count == 2)
        client.complete(1, result)

        try await eventually { owners.allSatisfy { $0.model.updates?.value.snapshot?.revision == 500 } }
        #expect(client.calls.peak == 1)
        #expect(client.calls.reads.count == 2)
        #expect(client.calls.listeners.count == 1)
        for (i, app) in owners.enumerated() {
            #expect(app.model.threads[0].entries.last?.block == .reply("sample 500"))
            #expect(app.model.selected == ids[i])
            #expect(app.model.draft.text == drafts[i])
            let editor = app.root.composer.editor
            #expect(editor.string == texts[i])
            #expect(editor.selectedRange() == selections[i])
            #expect(app.window.firstResponder === editor)
        }
        #expect(composing.hasMarkedText())
        let joined = owner(workspace)
        #expect(joined.model.threads[0].entries.last?.block == .reply("sample 500"))
        #expect(joined.model.threads[0].draft.text.isEmpty)
        joined.window.close()
        for app in owners.dropLast() { app.window.close() }
        #expect(client.calls.cancelledListeners.isEmpty)
        notify(.changed)
        owners[3].window.close()
        #expect(client.calls.cancelledListeners == [0])
        #expect(client.calls.cancelledReads == [2])
        client.complete(2, WorkspaceSnapshot(revision: 700))
        notify(.disconnected)
        #expect(client.calls.retries.isEmpty)
    }

    @Test func burstAcrossDistinctThreadsIncludesTheLastVisibleChange() async throws {
        let client = ControlledUpdates()
        let workspace = MockWorkspace(client: client)
        let apps = (0..<4).map { _ in owner(workspace) }
        defer { for app in apps { app.window.close() } }
        let pinned = apps[0].model.threads[0]
        let count = apps[0].model.threads.count
        for app in apps { app.model.perform(.select(pinned.id)) }
        try #require(client.calls.listeners.count == 1)
        let listener = client.calls.listeners[0]
        listener(.ready)
        let burst = await Task.detached {
            var snapshot = WorkspaceSnapshot()
            for i in 1..<500 {
                let thread = Conversation(project: "lil-code", title: "New sample \(i)")
                snapshot.put(ThreadUpdate(thread))
                listener(.changed)
            }
            var visible = pinned
            visible.title = "Last change"
            visible.entries = [Entry(.reply("Visible result"))]
            snapshot.put(ThreadUpdate(visible))
            listener(.changed)
            return snapshot
        }.value
        #expect(burst.threads.count == 500)
        #expect(client.calls.reads.count == 1)
        client.complete(0, WorkspaceSnapshot())
        try #require(client.calls.reads.count == 2)
        client.complete(1, burst)
        try await eventually { apps.allSatisfy { $0.model.updates?.value.snapshot?.revision == 500 } }
        for app in apps {
            #expect(app.model.threads.count == count + 499)
            #expect(app.model.selected == pinned.id)
            #expect(app.model.current?.entries.last?.block == .reply("Visible result"))
            #expect(app.root.sidebar.rows.first(where: { $0.item == .thread(pinned.id) })?.title == "Last change")
            #expect(app.window.title == "\(pinned.project) / Last change — \(AppEdition.current.name)")
        }
        #expect(client.calls.peak == 1)
        #expect(client.calls.reads.count == 2)
    }

    @Test func aLowerRevisionInAnotherScopeCannotMixIdenticalThreadIDs() async throws {
        let client = ControlledUpdates()
        let workspace = MockWorkspace(client: client)
        let app = owner(workspace)
        defer { app.window.close() }
        let model = app.model
        let id = UUID()
        func snapshot(_ text: String, _ revision: UInt64) -> WorkspaceSnapshot {
            var snapshot = WorkspaceSnapshot(revision: revision - 1)
            let thread = Conversation(
                id: id, project: model.project, title: text, draft: model.draft,
                entries: [Entry(.reply(text))])
            snapshot.put(ThreadUpdate(thread))
            return snapshot
        }
        client.calls.listeners[0](.ready)
        client.complete(0, snapshot("Work only", 80))
        try await eventually { model.threads.first?.id == id }
        model.perform(.select(id))
        let editor = app.root.composer.editor
        editor.insertText("Work draft", replacementRange: editor.selectedRange())
        let undo = editor.undoManager
        model.perform(.new(model.project))
        model.perform(.account("personal"))
        #expect(!model.threads.contains { $0.id == id })
        #expect(!app.root.sidebar.rows.contains { $0.title == "Work only" })
        client.calls.listeners[1](.ready)
        client.complete(1, snapshot("Personal only", 1))
        try await eventually { model.threads.first?.title == "Personal only" }
        model.perform(.select(id))
        #expect(model.current?.entries.first?.block == .reply("Personal only"))
        #expect(editor.string.isEmpty)
        #expect(editor.undoManager !== undo)
        editor.insertText("Personal draft", replacementRange: editor.selectedRange())
        model.perform(.new(model.project))
        model.perform(.account("work"))
        #expect(!app.root.sidebar.rows.contains { $0.title == "Personal only" })
        #expect(model.threads.first?.title == "Work only")
        client.calls.listeners[2](.ready)
        client.complete(1, WorkspaceSnapshot(revision: 900))
        client.complete(2, snapshot("Updated work", 81))
        try await eventually { model.threads.first?.title == "Updated work" }
        model.perform(.select(id))
        #expect(editor.string == "Work draft")
        #expect(editor.undoManager === undo)
        #expect(model.current?.entries.first?.block == .reply("Updated work"))
        #expect(model.updates?.value.snapshot?.revision == 81)
    }

    @Test func completedReadsShareOnePendingMainActorDelivery() async throws {
        let client = ControlledUpdates()
        let scope = UpdateScope(Draft().identity, grant: "sample")
        var revisions: [UInt64] = []
        let feed = UpdateFeed(scope: scope, client: client) { state in
            revisions.append(state.snapshot?.revision ?? 0)
        }
        feed.send(.open)
        defer { feed.send(.close) }
        let listener = client.calls.listeners[0]
        listener(.ready)
        // These reads all finish before the main actor yields. They exercise
        // delivery coalescing independently of grouping concurrent invalidations.
        for index in 0..<500 {
            if index > 0 { listener(.changed) }
            client.complete(index, WorkspaceSnapshot(revision: UInt64(index + 1)))
        }
        #expect(revisions.isEmpty)
        try await eventually { !revisions.isEmpty }
        #expect(revisions == [500])
    }

    @Test(.dependency(\.continuousClock, TestClock<Duration>()))
    func remoteStopWinsAgainstAnOlderWriter() async throws {
        @Dependency(\.continuousClock, as: TestClock<Duration>.self) var clock
        let workspace = MockWorkspace()
        let sender = owner(workspace)
        let reader = owner(workspace)
        defer {
            sender.window.close()
            reader.window.close()
        }
        sender.model.draft.text = "Stop from the second window"
        sender.model.perform(.send)
        let id = try #require(sender.model.selected)
        try await eventually {
            guard let thread = reader.model.threads.first, thread.id == id else { return false }
            return thread.phase == .streaming && thread.entries.count > 1
        }
        reader.model.perform(.select(id))
        reader.model.perform(.stop)
        try await eventually { sender.model.current?.phase == .idle }
        await clock.advance(by: .seconds(30))
        try await clock.checkSuspension()
        #expect(sender.model.current?.entries.last?.block == .status("Stopped"))
        #expect(reader.model.current?.entries.last?.block == .status("Stopped"))
    }

    @Test func swappingOneClientKeepsTheWorkspaceAndTheOtherWindowIndependent() async throws {
        let original = ControlledClient()
        let replacement = ControlledClient()
        let workspace = MockWorkspace(conversations: original)
        let sender = owner(workspace)
        let reader = owner(workspace)
        defer {
            sender.window.close()
            reader.window.close()
        }
        let feature = sender.model.conversations
        let previous = try #require(feature.client)
        feature.replaceClient(.streaming(replacement))
        sender.model.draft.text = "Replaced"
        sender.model.perform(.send)
        let id = try #require(sender.model.selected)
        try #require(replacement.calls.map(\.input.text) == ["Replaced"] && original.calls.isEmpty)
        let events = try #require(replacement.streams.first)
        feature.replaceClient(previous)
        sender.model.draft.text = "Keep private"
        events.yield(.delta("Still running"))
        events.finish()
        try await eventually {
            reader.model.threads.first?.id == id && reader.model.threads.first?.phase == .idle
                && sender.model.current?.phase == .idle
        }
        reader.model.perform(.select(id))
        #expect(reader.model.current?.entries.last?.block == .reply("Still running"))
        #expect(reader.model.draft.text.isEmpty)
        reader.model.draft.text = "Original"
        reader.model.perform(.send)
        try #require(original.calls.map(\.input.text) == ["Original"] && replacement.calls.count == 1)
        let reply = try #require(original.streams.first)
        reply.yield(.delta("From the other window"))
        reply.finish()
        try await eventually { sender.model.current?.entries.last?.block == .reply("From the other window") }
        #expect(sender.model.draft.text == "Keep private")
    }

    @Test func closingTheSenderLeavesTheSharedTurnRunning() async throws {
        let client = ControlledClient()
        let workspace = MockWorkspace(conversations: client)
        let sender = owner(workspace)
        let reader = owner(workspace)
        defer { reader.window.close() }
        sender.model.perform(.access(.ask))
        sender.model.draft.text = "Close while streaming"
        sender.model.perform(.send)
        let id = try #require(sender.model.selected)
        let reply = try #require(client.streams.first)
        sender.window.close()
        reply.yield(.request(MockClient.review))
        reply.finish()
        try await eventually {
            reader.model.threads.first { $0.id == id }?.phase == .waiting(MockClient.review)
        }
    }

    @Test func recoveryAtTheSameRevisionAndCancellation() async throws {
        let client = ControlledUpdates()
        let app = owner(MockWorkspace(client: client))
        let updates = try #require(app.model.updates)
        let notify = client.calls.listeners[0]
        notify(.ready)
        client.complete(0, WorkspaceSnapshot(revision: 7))
        try await eventually { updates.value.snapshot?.revision == 7 }
        notify(.changed)
        client.complete(1, nil)
        try await eventually { updates.value.phase == .readFailed }
        notify(.changed)
        client.complete(2, WorkspaceSnapshot(revision: 7))
        try await eventually { updates.value.phase == .online }
        #expect(updates.value.snapshot?.revision == 7)
        notify(.changed)
        notify(.disconnected)
        #expect(client.calls.cancelledReads == [3])
        try await eventually { updates.value.phase == .reconnecting }
        client.complete(3, WorkspaceSnapshot(revision: 20))
        notify(.changed)
        client.calls.retries[0]()
        #expect(client.calls.reads.count == 4)
        try #require(client.calls.listeners.count == 2)
        let second = client.calls.listeners[1]
        second(.ready)
        client.complete(4, WorkspaceSnapshot(revision: 6))
        try await eventually { updates.value.phase == .online }
        #expect(updates.value.snapshot?.revision == 7)
        second(.changed)
        client.complete(5, WorkspaceSnapshot(revision: 8))
        try await eventually { updates.value.snapshot?.revision == 8 }
        second(.disconnected)
        app.window.close()
        #expect(client.calls.cancelledRetries == [1])
        client.calls.retries[1]()
        second(.ready)
        #expect(client.calls.listeners.count == 2)
        #expect(client.calls.reads.count == 6)
    }

    @Test func serverAccountAndGrantAreSeparate() async throws {
        let client = ControlledUpdates()
        let workspace = MockWorkspace(client: client)
        let app = owner(workspace)
        let other = owner(workspace, grant: "other")
        defer {
            app.window.close()
            other.window.close()
        }
        let model = app.model
        let first = client.calls.listeners[0]
        first(.ready)
        model.perform(.account("personal"))
        model.perform(.host(.mini))
        let scopes = client.calls.scopes
        try #require(scopes.count == 4)
        #expect(Set(scopes).count == 4)
        #expect(scopes.map(\.account) == ["work", "work", "personal", "personal"])
        #expect(scopes.map(\.server) == [.mac, .mac, .mac, .mini])
        #expect(client.calls.cancelledListeners == [0, 2])
        client.complete(0, WorkspaceSnapshot(revision: 800))
        first(.ready)
        client.calls.listeners[3](.ready)
        client.complete(1, WorkspaceSnapshot(revision: 2))
        try await eventually { model.updates?.value.snapshot?.revision == 2 }
        #expect(other.model.updates?.value.snapshot == nil)
        model.perform(.connection("personal", .mini, false))
        #expect(client.calls.cancelledListeners == [0, 2, 3])
        #expect(model.updates?.value.snapshot == nil)
    }

    @Test(.dependency(\.continuousClock, ScriptClock()))
    func sendAndApprovalTravelThroughTheAppMock() async throws {
        let workspace = MockWorkspace()
        let sender = owner(workspace)
        let reader = owner(workspace)
        let restricted = owner(workspace, grant: "other")
        defer {
            sender.window.close()
            reader.window.close()
            restricted.window.close()
        }
        sender.model.perform(.access(.ask))
        sender.model.draft.text = "Sample request"
        sender.model.perform(.send)
        let id = try #require(sender.model.selected)
        sender.model.draft.text = "Private draft"
        try await eventually {
            if case .waiting = reader.model.threads.first(where: { $0.id == id })?.phase { return true }
            return false
        }
        #expect(reader.model.selected == nil)
        reader.model.perform(.select(id))
        #expect(reader.model.draft.text.isEmpty)
        reader.model.draft.text = "Reader draft"
        guard case .waiting(let approval) = reader.model.current?.phase else {
            Issue.record("Expected a pending request")
            return
        }
        reader.model.perform(.respond(id, approval, false))
        try await eventually { sender.model.current?.phase == .idle }
        #expect(
            sender.model.current?.entries.last?.block
                == .reply("I skipped the proposed edit. The project is unchanged."))
        #expect(sender.model.draft.text == "Private draft")
        #expect(reader.model.draft.text == "Reader draft")
        #expect(!restricted.model.threads.contains { $0.id == id })
    }
}
