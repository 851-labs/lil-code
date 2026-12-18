import Testing

@testable import SharedEventsPrototype

@MainActor struct SharedEventsTests {
    let client = ControlledClient()
    let first = Snapshot(revision: 1, agents: sampleAgents(3))

    @Test func sharedCacheAndLocalSelection() throws {
        let hub = client.makeHub()
        var history: [AgentListState] = []
        let a = hub.open(sampleScope) { history.append($0) }
        #expect(history.map(\.feed.phase) == [.connecting])
        let stream = try #require(client.streams.first)
        stream.deliver(.ready)
        stream.deliver(.ready)
        let b = hub.open(sampleScope) { _ in }
        #expect(client.streams.count == 1)
        #expect(client.reads.count == 1)
        client.reads[0].deliver(first)
        a.send(.select("0"))
        b.send(.select("1"))
        b.send(.select("missing"))
        var late: [AgentListState] = []
        let c = hub.open(sampleScope) { late.append($0) }
        #expect(client.reads.count == 1)
        #expect(late.count == 1)
        #expect(c.state.feed.snapshot == first)
        #expect(c.state.selectedID == nil)
        #expect(b.state.selectedID == "1")
        #expect(a.state.selectedID == "0")

        stream.deliver(.changed)
        let pending = try #require(client.reads.last)
        a.close()
        a.close()
        #expect(stream.active && pending.active)
        let count = history.count
        pending.deliver(Snapshot(revision: 2, agents: sampleAgents(1)))
        #expect(b.state.selectedID == nil)
        #expect(c.state.feed == b.state.feed)
        #expect(a.state.feed.snapshot == first)
        #expect(history.count == count)
        b.close()
        #expect(stream.active)
        stream.deliver(.changed)
        let finalRead = try #require(client.reads.last)
        c.close()
        #expect(stream.cancellations == 1)
        #expect(finalRead.cancellations == 1)
        let reopened = hub.open(sampleScope) { _ in }
        finalRead.deliver(first)
        stream.deliver(.disconnected)
        #expect(client.retries.isEmpty)
        #expect(client.streams.count == 2)
        #expect(reopened.state == AgentListState())
        reopened.close()
    }

    @Test func eachAuthorizationBoundaryHasItsOwnFeed() {
        let hub = client.makeHub()
        let scopes = [
            sampleScope,
            StreamScope(serverID: "remote", accountID: "first", grantID: "alpha"),
            StreamScope(serverID: "local", accountID: "second", grantID: "alpha"),
            StreamScope(serverID: "local", accountID: "first", grantID: "beta"),
        ]
        let windows = scopes.map { hub.open($0) { _ in } }
        #expect(client.streams.compactMap(\.scope) == scopes)
        for stream in client.streams { stream.deliver(.ready) }
        #expect(client.reads.compactMap(\.scope) == scopes)
        for (index, read) in client.reads.enumerated().reversed() {
            let agent = Agent(id: "shared-id", name: "Scope \(index)", running: false)
            read.deliver(Snapshot(revision: 1, agents: [agent]))
        }
        #expect(windows.compactMap { $0.state.agents.first?.name } == scopes.indices.map { "Scope \($0)" })
        windows[0].close()
        #expect(client.streams.filter(\.active).compactMap(\.scope) == Array(scopes.dropFirst()))
        for window in windows { window.close() }
    }

    @Test func reconnectInvalidatesBothCallbacksAndResynchronizes() throws {
        let hub = client.makeHub()
        let a = hub.open(sampleScope) { _ in }
        let b = hub.open(sampleScope) { _ in }
        let old = try #require(client.streams.first)
        old.deliver(.ready)
        client.reads[0].deliver(first)
        a.send(.select("2"))
        old.deliver(.changed)
        old.deliver(.changed)
        let stale = try #require(client.reads.last)
        let wrong = Snapshot(revision: 99, agents: [])
        stale.onCancel = { [weak stale] in stale?.deliver(wrong) }
        old.deliver(.disconnected)
        old.deliver(.disconnected)
        #expect(stale.cancellations == 1)
        #expect(old.cancellations == 1)
        #expect(client.retries.count == 1)
        #expect(a.state.feed == FeedState(phase: .reconnecting, snapshot: first))
        #expect(a.state.selectedID == "2")
        client.retries[0].deliver(())
        client.retries[0].deliver(())
        #expect(client.streams.count == 2)
        let current = try #require(client.streams.last)
        current.deliver(.ready)
        old.deliver(.changed)
        old.deliver(.disconnected)
        stale.deliver(wrong)
        let replacement = try #require(client.reads.last)
        #expect(replacement.active)
        let latest = Snapshot(revision: 2, agents: sampleAgents(3, running: true))
        replacement.deliver(latest)
        stale.deliver(wrong)
        #expect(a.state.feed == FeedState(phase: .online, snapshot: latest))
        #expect(a.state.feed == b.state.feed)
        #expect(client.reads.count == 3)
        #expect(client.retries.count == 1)
        a.close()
        b.close()
        #expect(current.cancellations == 1)
    }

    @Test func lastWindowCancelsScheduledReconnect() throws {
        let hub = client.makeHub()
        let a = hub.open(sampleScope) { _ in }
        let b = hub.open(sampleScope) { _ in }
        client.streams[0].deliver(.disconnected)
        let retry = try #require(client.retries.first)
        b.close()
        #expect(retry.active)
        a.close()
        #expect(retry.cancellations == 1)
        retry.deliver(())
        #expect(client.streams.count == 1)
        #expect(client.reads.isEmpty)
    }

    @Test func sameRevisionClearsFailureWithoutRegressingRows() {
        let hub = client.makeHub()
        let window = hub.open(sampleScope) { _ in }
        let stream = client.streams[0]
        stream.deliver(.ready)
        client.reads[0].deliver(first)
        stream.deliver(.changed)
        stream.deliver(.changed)
        client.reads[1].deliver(nil)
        #expect(window.state.feed == FeedState(phase: .readFailed, snapshot: first))
        #expect(client.reads.count == 3)
        client.reads[2].deliver(first)
        #expect(window.state.feed == FeedState(phase: .online, snapshot: first))
        stream.deliver(.changed)
        client.reads[3].deliver(Snapshot(revision: 0, agents: []))
        stream.deliver(.changed)
        client.reads[4].deliver(Snapshot(revision: 1, agents: []))
        #expect(window.state.feed == FeedState(phase: .online, snapshot: first))
        window.close()
    }

    @Test func changesDuringFollowUpRequestOneFurtherSnapshot() throws {
        let hub = client.makeHub()
        let window = hub.open(sampleScope) { _ in }
        let stream = try #require(client.streams.first)
        stream.deliver(.ready)
        stream.deliver(.changed)
        client.reads[0].deliver(first)
        try #require(client.reads.count == 2)
        stream.deliver(.changed)
        stream.deliver(.changed)
        client.reads[0].deliver(nil)
        #expect(client.reads[1].active)
        #expect(window.state.feed.phase == .online)
        client.reads[1].deliver(first)
        try #require(client.reads.count == 3)
        let final = Snapshot(revision: 3, agents: [])
        client.reads[2].deliver(final)
        #expect(window.state.feed.snapshot == final)
        #expect(client.reads.count == 3)
        #expect(client.peakReads == 1)
        window.close()
    }

    @Test func fiveHundredAgentsCoalesceWhileReading() throws {
        let hub = client.makeHub()
        var renders = 0
        let windows = (0..<4).map { _ in hub.open(sampleScope) { _ in renders += 1 } }
        #expect(client.streams.count == 1)
        let stream = try #require(client.streams.first)
        stream.deliver(.ready)
        var agents = sampleAgents(500)
        let initial = Snapshot(revision: 0, agents: agents)
        for (index, agent) in agents.enumerated() {
            agents[index] = Agent(id: agent.id, name: agent.name, running: true)
            stream.deliver(.changed)
        }
        #expect(client.reads.count == 1)
        #expect(renders == 2 * windows.count)
        client.reads[0].deliver(initial)
        try #require(client.reads.count == 2)
        client.reads[1].deliver(Snapshot(revision: 500, agents: agents))
        #expect(client.peakReads == 1)
        #expect(client.reads.count == 2)
        #expect(client.reads.allSatisfy { !$0.active })
        #expect(renders == 4 * windows.count)
        let expected = Snapshot(revision: 500, agents: sampleAgents(500, running: true))
        for window in windows {
            #expect(window.state.feed == FeedState(phase: .online, snapshot: expected))
            window.close()
        }
        #expect(stream.cancellations == 1)
    }
}
