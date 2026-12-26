import Clocks
import Dependencies
import DependenciesTestSupport
import Foundation
import MisoLive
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

@Suite(.dependency(\.continuousClock, ContinuousClock()))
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
            #expect(window.state?.transcripts["visible"]?.entries.first?.replyText == "Last visible update")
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

    @Test(.dependency(\.continuousClock, TestClock<Duration>()))
    func reconnectWaitsForReadyAndRevocationClearsSnapshots() async throws {
        @Dependency(\.continuousClock, as: TestClock<Duration>.self) var clock
        let fixture = FeedFixture(manualReady: true)
        let feed = try await fixture.feed()
        let window = await FeedWindow(feed)
        try await until { await fixture.subscriptions == 1 }
        await fixture.ready()
        await fixture.change("outside")
        try await until { await fixture.frames == 2 }
        await clock.advance(by: .milliseconds(34))
        #expect(await fixture.listCount == 0)
        await clock.advance(by: .milliseconds(1))
        try await until { window.state?.phase == .ready }
        await fixture.disconnect()
        try await until { window.state?.phase == .retrying }
        await fixture.replace([Row(title: "While disconnected", sequence: 2)])
        await clock.advance(by: .milliseconds(249))
        #expect(await fixture.subscriptions == 1)
        await clock.advance(by: .milliseconds(1))
        try await until { await fixture.subscriptions == 2 }
        #expect(await fixture.listCount == 1)
        await fixture.ready()
        await fixture.change("outside")
        try await until { await fixture.frames == 4 }
        await clock.advance(by: .milliseconds(35))
        try await until { window.state?.threads.first?.title == "While disconnected" }
        await fixture.fail("events", status: 401)
        await fixture.disconnect()
        try await until { window.state?.phase == .retrying }
        await clock.advance(by: .milliseconds(250))
        try await until { window.state?.phase == .denied }
        #expect(window.state?.status == 401)
        #expect(window.state?.transcripts.isEmpty == true)
        #expect(window.state?.threads.isEmpty == true)
        await feed.refresh()
        let another = await FeedWindow(feed)
        try await until { another.state?.phase == .denied }
        try await clock.checkSuspension()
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

    @Test func fiveHundredStreamingThreadsFetchOnlyThePagesInView() async throws {
        let rows = (0..<500).map { Row(id: "active\($0)", status: "running") }
        let fixture = FeedFixture(rows)
        let feed = try await fixture.feed()
        let first = await FeedWindow(feed, selected: "active499")
        let second = await FeedWindow(feed, selected: "active390")
        try await until { first.state?.phase == .ready && second.state?.phase == .ready }
        #expect(first.state?.threads.count == 500)
        #expect(Set(await fixture.reads) == ["active499", "active390"])
        #expect(first.state?.transcripts["active2"] == nil)
        await feed.select(window: first.id, threadID: "active2")
        try await until { first.state?.transcripts["active2"] != nil }
        #expect(Set(await fixture.reads) == ["active499", "active390", "active2"])
        #expect(second.state?.transcripts["active390"] != nil)
        await feed.close()
    }

    @Test func selectionAccountAndActiveThreadsControlDetailReads() async throws {
        var rows = [
            Row(), Row(id: "other"), Row(id: "active", status: "running"), Row(id: "decision", status: "waiting"),
            Row(id: "stop", status: "stopping"), Row(id: "excluded", account: "b", status: "waiting"),
            Row(id: "remote", owner: "other", status: "running"), Row(id: "unbound", account: nil),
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

    @Test func noProjectNeverReadsOtherConversationsOrCheckoutData() async throws {
        var rows = [
            Row(project: nil, access: "none"),
            Row(id: "another", project: nil, access: "none", status: "running"),
            Row(id: "inProject", access: "edit", status: "waiting"),
            Row(id: "folder", project: "outside", access: "none"),
            Row(id: "unbound", account: nil, project: nil, access: "none"),
            Row(id: "other", account: "b", project: nil, access: "none", status: "running"),
            Row(id: "remote", owner: "other", project: nil, access: "none", status: "running"),
            Row(id: "invalid", project: nil, access: "edit", status: "waiting"),
            Row(id: "leaked", project: nil, access: "none", path: "/project"),
            Row(id: "worktree", project: nil, access: "none", worktree: true),
        ]
        let fixture = FeedFixture(rows, omitted: ["project.list"], manualReady: true, project: nil)
        let feed = try await fixture.feed(projectID: nil)
        let main = await FeedWindow(feed)
        let stale = await FeedWindow(feed, selected: "inProject")
        try await until { await fixture.subscriptions == 1 }
        await fixture.ready()
        try await until { main.state?.phase == .ready && stale.state?.phase == .ready }
        let view = try #require(main.state)
        #expect(view.threads.map(\.threadID) == ["visible", "another"])
        #expect(view.projects.isEmpty && view.branches.isEmpty && view.changes.isEmpty)
        #expect(stale.state?.transcripts["inProject"] == nil)
        #expect(view.transcripts["visible"]?.turns.first?.access == "none")
        #expect(await fixture.reads == ["visible", "another"])

        rows[0].title = "Updated"
        rows[0].sequence += 1
        await fixture.replace(rows)
        await fixture.change("p")
        try await until { await fixture.frames == 2 }
        try await Task.sleep(for: .milliseconds(100))
        #expect(await fixture.listCount == 1)
        await fixture.change(nil)
        try await until { main.state?.threads.first?.title == "Updated" }
        #expect(await fixture.projectCount == 0)
        #expect(await fixture.branchCount == 0)
        #expect(await fixture.reviews.isEmpty)
        await feed.close()
    }

    @Test(arguments: [
        Row(owner: "other"), Row(account: "other"), Row(project: nil, access: "none"),
        Row(project: "outside"), Row(path: "/other"), Row(access: "none", path: "/project"),
    ])
    func rejectChangedScopeBetweenListingAndReading(_ replacement: Row) async throws {
        let fixture = FeedFixture()
        await fixture.overrideRead(with: replacement)
        let feed = try await fixture.feed()
        let window = await FeedWindow(feed)
        try await until { window.state?.readFailed == true }
        #expect(window.state?.threads.isEmpty == true && window.state?.transcripts.isEmpty == true)
        #expect(await fixture.reviews.isEmpty)
        await fixture.overrideRead(with: nil)
        try await until { window.state?.phase == .ready }
        #expect(window.state?.transcripts["visible"]?.thread.accountID == "a")
        await feed.close()
    }

    @Test func aWorktreeCanUseADistinctCheckoutButALocalThreadCannot() async throws {
        let rows = [
            Row(path: "/project"), Row(id: "local", path: "/other", status: "waiting"),
            Row(id: "tree", access: "edit", path: "/other", worktree: true, status: "waiting"),
            Row(id: "downgraded", access: "none", worktree: true),
        ]
        let fixture = FeedFixture(rows)
        let feed = try await fixture.feed()
        let window = await FeedWindow(feed)
        try await until { window.state?.phase == .ready }
        #expect(window.state?.threads.map(\.threadID) == ["visible", "tree", "downgraded"])
        #expect(window.state?.transcripts["tree"]?.thread.path == "/other")
        #expect(await fixture.reads == ["visible", "tree"])
        await feed.close()
    }

    @Test func droppingAccessClearsTheSavedPatchAndLosingTrustClearsTheProject() async throws {
        let fixture = FeedFixture()
        let feed = try await fixture.feed()
        let window = await FeedWindow(feed)
        try await until { window.state?.changes["visible"] != nil }
        await fixture.replace([Row(access: "none", sequence: 2)])
        await fixture.change()
        try await until { window.state?.transcripts["visible"]?.sequence == 2 }
        #expect(window.state?.changes.isEmpty == true)
        #expect(await fixture.reviews == ["visible"])
        await fixture.revokeTrust()
        await fixture.change()
        try await until { window.state?.projects.first?.trusted == false }
        let view = try #require(window.state)
        #expect(view.threads.isEmpty && view.transcripts.isEmpty && view.branches.isEmpty)
        #expect(await fixture.reads == ["visible", "visible"])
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
        #expect(history.entries.map(\.messageText) == ["Original", "Revised"])
        #expect(history.entries.map(\.entryID) == ["item1", "item\(UInt64.max)"])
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
        let b = try await second.feed(accountID: "b")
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
        let unbound = FeedFixture(account: nil)
        let noProject = FeedFixture(project: nil)
        let differentBytes = FeedFixture(account: "e\u{301}")
        let blocked: [(WorkspaceFeed, WorkspaceView.Phase)] = [
            (try await noRead.feed(), .denied), (try await older.feed(), .unsupported),
            (try await limited.feed(accountID: "b"), .denied), (try await limited.feed(projectID: "q"), .denied),
            (try await limited.feed(projectID: nil), .denied), (try await noProject.feed(), .denied),
            (try await unbound.feed(), .denied), (try await differentBytes.feed(accountID: "é"), .denied),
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
