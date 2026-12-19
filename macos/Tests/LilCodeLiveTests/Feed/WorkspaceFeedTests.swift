import Foundation
import LilCodeLive
import Testing

@MainActor private final class FeedWindow {
    let id = UUID()
    var state: WorkspaceView?
    var deliveries = 0
    var titles: [String] = []
    private var task: Task<Void, Never>?

    init(_ feed: WorkspaceFeed, selected: String? = "visible") async {
        let updates = await feed.observe(window: id, selected: selected)
        task = Task { [weak self] in
            for await value in updates {
                guard let self, !Task.isCancelled else { return }
                deliveries += 1
                state = value
                if let row = value.threads.first { titles.append(row.title) }
            }
        }
    }

    deinit { task?.cancel() }
    func cancel() { task?.cancel() }
}

@MainActor struct WorkspaceFeedTests {
    typealias Row = FeedFixture.Row
    private struct Timeout: Error {}

    private func until(_ ready: () async -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(6)
        while !(await ready()) {
            guard ContinuousClock.now < deadline else { throw Timeout() }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    @Test(arguments: [1, 500])
    func fourWindowsShareOneBurstAndOneTrailingRead(threadCount: Int) async throws {
        var rows = [Row()]
        rows += (1..<threadCount).map { Row(id: "t\($0)") }
        let fixture = FeedFixture(rows, manualReady: true)
        let feed = try await fixture.feed()
        var windows = [FeedWindow]()
        for _ in 0..<4 { windows.append(await FeedWindow(feed)) }
        try await until { await fixture.subscriptions == 1 }
        #expect(await fixture.listCount == 0)
        await fixture.pause()
        await fixture.ready()
        try await until { await fixture.isPaused }
        await fixture.burst(500)
        try await until { await fixture.frames == 503 }
        #expect(await fixture.listCount == 1)
        await fixture.resume()
        try await until { windows.allSatisfy { $0.state?.threads.first?.title == "Last visible update" } }
        for window in windows {
            #expect(window.state?.threads.count == threadCount)
            if threadCount == 500 { #expect(window.state?.threads.last?.title == "Changed 499") }
            #expect(window.state?.transcripts["visible"]?.items.first?.text == "Last visible update")
            #expect(window.deliveries <= 3)
        }
        #expect(await fixture.listCount == 2)
        #expect(await fixture.reads == ["visible", "visible"])
        #expect(await fixture.subscriptions == 1)
        for window in windows.dropLast() { await feed.remove(window: window.id) }
        #expect(await fixture.ended == 0)
        windows.last?.cancel()
        try await until { await fixture.ended == 1 }
        await feed.close()
    }

    @Test func readFailureRecoversAtSameSequenceAndRejectsOlderResults() async throws {
        let fixture = FeedFixture([Row(sequence: .max)])
        let feed = try await fixture.feed()
        let window = await FeedWindow(feed)
        try await until { window.state?.phase == .ready }
        let original = try #require(window.state?.generation)
        await fixture.fail("threadRead", status: 503)
        await fixture.change()
        try await until { window.state?.readFailed == true }
        #expect(window.state?.status == 503)
        #expect(window.state?.transcripts["visible"]?.sequence == Int64.max)
        try await until { window.state?.phase == .ready }
        #expect(window.state?.status == nil)
        #expect(window.state?.readFailed == false)
        #expect(window.state?.generation == original + 2)

        await fixture.replace([Row(title: "Stale", sequence: 2)])
        await fixture.change()
        try await until { window.state?.readFailed == true }
        #expect(!window.titles.contains("Stale"))
        await fixture.replace([Row(sequence: .max)])
        try await until { window.state?.phase == .ready }
        #expect(window.state?.transcripts["visible"]?.thread.title == "Original")
        await feed.close()
    }

    @Test func reconnectWaitsForReadyAndRevocationClearsSnapshots() async throws {
        let fixture = FeedFixture(manualReady: true)
        let feed = try await fixture.feed()
        let window = await FeedWindow(feed)
        try await until { await fixture.subscriptions == 1 }
        await fixture.ready()
        try await until { window.state?.phase == .ready }
        await fixture.disconnect()
        try await until { window.state?.phase == .retrying }
        await fixture.replace([Row(title: "While disconnected", sequence: 2)])
        try await until { await fixture.subscriptions == 2 }
        #expect(await fixture.listCount == 1)
        await fixture.ready()
        try await until { window.state?.threads.first?.title == "While disconnected" }
        await fixture.fail("events", status: 401)
        await fixture.disconnect()
        try await until { window.state?.phase == .denied }
        #expect(window.state?.status == 401)
        #expect(window.state?.transcripts.isEmpty == true)
        #expect(window.state?.threads.isEmpty == true)
        await feed.refresh()
        let another = await FeedWindow(feed)
        try await until { another.state?.phase == .denied }
        try await Task.sleep(for: .milliseconds(350))
        #expect(await fixture.subscriptions == 2)
        await feed.close()
    }

    @Test func optionalReadRevocationIsTerminal() async throws {
        let fixture = FeedFixture()
        let feed = try await fixture.feed()
        await fixture.fail("changesDiff", status: 403)
        let window = await FeedWindow(feed)
        try await until { window.state?.phase == .denied }
        #expect(window.state?.status == 403)
        #expect(window.state?.changes.isEmpty == true)
        try await until { await fixture.ended == 1 }
        await feed.close()
    }

    @Test func selectionAccountAndActiveThreadsControlDetailReads() async throws {
        var rows = [
            Row(), Row(id: "other"), Row(id: "active", status: "running"), Row(id: "decision", status: "waiting"),
            Row(id: "stop", status: "stopping"), Row(id: "excluded", account: "b", status: "waiting"),
        ]
        let fixture = FeedFixture(rows)
        let feed = try await fixture.feed()
        let window = await FeedWindow(feed)
        try await until { window.state?.phase == .ready }
        let view = try #require(window.state)
        #expect(view.projects.map(\.projectID) == ["p"])
        #expect(view.threads.count == 5)
        #expect(view.branches["p"]?.branch == "main")
        #expect(view.transcripts["decision"]?.pending.first?.approvalID == "pending")
        #expect(view.changes["visible"]?.turnID == "u2")
        #expect(await fixture.reads == ["visible", "active", "decision", "stop"])
        #expect(await fixture.reviews == ["visible"])

        rows[3].status = "completed"
        rows[3].sequence = 2
        await fixture.replace(rows)
        await feed.select(window: window.id, threadID: "other")
        try await until { window.state?.transcripts["other"] != nil }
        #expect(window.state?.transcripts["decision"]?.pending.isEmpty == true)
        #expect(window.state?.changes["decision"]?.turnID == "u2")
        #expect(await fixture.reads.contains("excluded") == false)
        await feed.close()
    }

    @Test func olderPagesAreLazyAndMergeCompleteTurnsWithoutDuplication() async throws {
        let fixture = FeedFixture([Row(turns: [UInt64.max], cursor: .max)])
        let feed = try await fixture.feed()
        let first = await FeedWindow(feed)
        let second = await FeedWindow(feed)
        try await until { first.state?.phase == .ready && second.state?.phase == .ready }
        #expect(await fixture.cursors.isEmpty)
        await feed.older(threadID: "visible")
        await feed.older(threadID: "visible")
        try await until { second.state?.transcripts["visible"]?.before == nil }
        #expect(await fixture.cursors == [UInt64.max])
        #expect(second.state?.transcripts["visible"]?.turns.map(\.number) == [1, UInt64.max])
        await fixture.replace([Row(title: "Revised", turns: [UInt64.max], cursor: .max, sequence: 2)])
        await fixture.change()
        try await until { first.state?.transcripts["visible"]?.sequence == 2 }
        let history = try #require(first.state?.transcripts["visible"])
        #expect(history.items.map(\.text) == ["Original", "Revised"])
        #expect(history.items.map(\.itemID) == ["item1", "item\(UInt64.max)"])
        #expect(history.before == nil)
        await feed.close()
    }

    @Test func obsoleteReadsCannotReachReopenedFeedAndClosingCancelsBackoff() async throws {
        let fixture = FeedFixture([Row(title: "Cancelled", sequence: .max)])
        let feed = try await fixture.feed()
        await fixture.pause()
        let first = await FeedWindow(feed)
        try await until { await fixture.isPaused }
        await feed.remove(window: first.id)
        try await until { await fixture.cancelledReads == 1 }
        try await until { await fixture.ended == 1 }
        await fixture.replace([Row(title: "After reopen")])
        let second = await FeedWindow(feed)
        try await until { second.state?.phase == .ready }
        await fixture.resume()
        await fixture.disconnect()
        try await until { second.state?.phase == .retrying }
        await feed.close()
        try await Task.sleep(for: .milliseconds(350))
        #expect(await fixture.subscriptions == 2)
        #expect(!second.titles.contains("Cancelled"))
        #expect(first.titles.isEmpty)
        #expect(second.state?.threads.first?.title == "After reopen")
    }

    @Test func switchingAccountsInvalidatesBufferedSnapshots() async throws {
        let first = FeedFixture([Row(title: "A", sequence: .max)])
        let second = FeedFixture([Row(title: "B", account: "b")], account: "b")
        let a = try await first.feed()
        let b = try await second.feed()
        let keeperA = await FeedWindow(a)
        let keeperB = await FeedWindow(b)
        try await until { keeperA.state?.phase == .ready && keeperB.state?.phase == .ready }

        let id = UUID()
        var old = await a.observe(window: id, selected: "visible").makeAsyncIterator()
        await a.remove(window: id)
        var other = await b.observe(window: id, selected: "visible").makeAsyncIterator()
        #expect(await old.next() == nil)
        let otherValue = await other.next()
        #expect(otherValue?.transcripts["visible"]?.sequence == 1)
        #expect(otherValue?.threads.first?.title == "B")
        await b.remove(window: id)

        var replaced = await a.observe(window: id, selected: "visible").makeAsyncIterator()
        var latest = await a.observe(window: id, selected: "visible").makeAsyncIterator()
        #expect(await replaced.next() == nil)
        let restored = await latest.next()
        #expect(restored?.transcripts["visible"]?.sequence == .max)
        #expect(restored?.threads.first?.title == "A")
        #expect(await first.subscriptions == 1)
        #expect(await second.subscriptions == 1)
        await a.close()
        await b.close()
    }

    @Test func missingOptionalDataPreservesApprovalsAndMissingStreamStopsReads() async throws {
        let fixture = FeedFixture([Row(), Row(id: "decision", status: "waiting")])
        await fixture.fail("gitBranchList", status: 409)
        await fixture.fail("changesDiff", status: 404)
        let feed = try await fixture.feed()
        let owner = await FeedWindow(feed)
        try await until { owner.state?.phase == .ready }
        #expect(owner.state?.branches.isEmpty == true)
        #expect(owner.state?.changes.isEmpty == true)
        #expect(owner.state?.transcripts["decision"]?.pending.count == 1)
        await fixture.fail("events", status: 404)
        await fixture.disconnect()
        try await until { owner.state?.phase == .unsupported }
        #expect(owner.state?.status == 404)
        #expect(owner.state?.transcripts.isEmpty == true)
        #expect(await fixture.listCount == 1)
        await feed.close()
    }

    @Test func unsupportedMethodsAndGrantRestrictionsNeverEarnAccess() async throws {
        let limited = FeedFixture(scopes: ["read", "future"], omitted: ["changes.diff"])
        let feed = try await limited.feed()
        let window = await FeedWindow(feed)
        try await until { window.state?.phase == .ready }
        #expect(await limited.branchCount == 0)
        #expect(await limited.reviews.isEmpty)
        await feed.close()

        let noRead = FeedFixture(scopes: ["run", "future"])
        let older = FeedFixture(omitted: ["thread.read"])
        let blocked: [(WorkspaceFeed, WorkspaceView.Phase)] = [
            (try await noRead.feed(), .denied), (try await older.feed(), .unsupported),
            (try await limited.feed(accountID: "b"), .denied), (try await limited.feed(projectID: "q"), .denied),
        ]
        for (feed, reason) in blocked {
            let observer = await FeedWindow(feed)
            try await until { observer.state?.phase == reason }
            await feed.close()
        }
        #expect(await limited.subscriptions == 1)
        #expect(await noRead.subscriptions == 0)
        #expect(await older.subscriptions == 0)
    }
}
