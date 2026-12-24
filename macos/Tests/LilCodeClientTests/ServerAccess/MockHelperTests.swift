import DependenciesTestSupport
import Foundation
import Testing

@testable import LilCodeClient

/// The first discovery succeeds. The profile changes just before the commit.
private struct ChangedProfile: HelperClient {
    let observed: ServerReport
    let latest: MockHelper

    func discover() async -> HelperDiscovery { .ready(observed) }
    func ensure() async throws -> ServerReport {
        Issue.record("A refused stop must never be followed by an ensure")
        return try await latest.ensure()
    }
    func stop(instance: UUID) async throws { try await latest.stop(instance: instance) }
}

struct MockHelperTests {
    @Test func fourCallersShareOneSimulatedStartPerProfile() async throws {
        let profile = MockHelper(.vacant)
        #expect(await profile.discover() == .vacant)
        let ids = try await withThrowingTaskGroup(of: UUID.self) { group in
            for _ in 0..<4 {
                group.addTask {
                    let report = try await profile.ensure()
                    return try #require(report.managedInstance)
                }
            }
            var ids: Set<UUID> = []
            for try await id in group { ids.insert(id) }
            return ids
        }
        try #require(ids.count == 1)
        let first = try #require(ids.first)
        let reused = try await profile.ensure()
        #expect(reused.managedInstance == first)
        #expect(await profile.discover() == .ready(reused))
        let other = try await MockHelper(.vacant).ensure()
        #expect(other.managedInstance != first)
        try await profile.stop(instance: first)
        #expect(await profile.discover() == .vacant)
    }

    @Test func discoveryFailuresDoNotMeanVacancy() async throws {
        for state in [HelperDiscovery.stale, .starting, .occupied, .unavailable] {
            let profile = MockHelper(state)
            await #expect(throws: HelperFailure.unresolved) { try await profile.ensure() }
            await #expect(throws: HelperFailure.unresolved) { try await profile.stop(instance: UUID()) }
            #expect(await profile.discover() == state)
        }
        for sample in [AccessSample.denied, .offline, .incompatible, .missingAccess] {
            var report = sample.report
            report.verifiedRead = false
            let profile = MockHelper(.ready(report))
            let refusal: HelperFailure = sample == .incompatible ? .incompatible : .denied
            await #expect(throws: refusal) { try await profile.ensure() }
            #expect(await profile.discover() == .ready(report))
        }
    }

    @Test func reuseDoesNotImplyOwnership() async throws {
        var earlier = AccessSample.older.report
        earlier.host = .mac
        earlier.updateAvailable = true
        let profile = MockHelper(.ready(earlier))
        #expect(try await profile.ensure() == earlier)
        #expect(earlier.canRead && earlier.availableUpdate == nil)
        await #expect(throws: HelperFailure.denied) { try await profile.stop(instance: UUID()) }
        #expect(await profile.discover() == .ready(earlier))
    }

    @Test func stopRechecksIdentityOwnershipAndWorkInsideTheProfile() async throws {
        let observed = AccessSample.update.report
        let id = try #require(observed.availableUpdate)
        var replaced = observed
        replaced.managedInstance = UUID()
        var external = observed
        external.managedInstance = nil
        var revoked = observed
        revoked.connection = .denied
        var busy = observed
        busy.work = .running
        var approval = observed
        approval.approval = AccessSample.approval.report.approval
        var unknown = observed
        unknown.work = .unknown("future")
        var peer = observed
        peer.host = .mini
        let cases: [(ServerReport, HelperFailure)] = [
            (replaced, .changed), (external, .denied), (revoked, .denied), (peer, .denied),
            (busy, .busy), (approval, .busy), (unknown, .busy),
        ]
        for (current, refusal) in cases {
            let profile = MockHelper(.ready(current))
            let client = ChangedProfile(observed: observed, latest: profile)
            await #expect(throws: refusal) { try await client.update(instance: id) }
            #expect(await profile.discover() == .ready(current))
            var state = AccessState(current)
            #expect(state.reduce(.request(.update(id))) == nil)
        }
    }

    @Test func replacingAnInstanceDoesNotElevateConversationPrivileges() async throws {
        var readOnly = AccessSample.update.report
        readOnly.grants = ["read", "unrecognized"]
        let owner = try #require(readOnly.availableUpdate)
        let profile = MockHelper(.ready(readOnly))
        let replacement = try await profile.update(instance: owner)
        #expect(replacement.grants == readOnly.grants)
        #expect(replacement.canRead && !replacement.canSend(attachments: false))
        #expect(replacement.managedInstance != owner && replacement.availableUpdate == nil)
    }

    @Test func answeringAnApprovalDoesNotTriggerAnUpdate() async throws {
        let earlier = AccessSample.approval.report
        let profile = MockHelper(.ready(earlier))
        let id = try #require(earlier.managedInstance)
        #expect(earlier.availableUpdate == nil)
        #expect(try await profile.ensure() == earlier)
        await #expect(throws: HelperFailure.busy) { try await profile.stop(instance: id) }
        let request = try #require(earlier.approval)
        let idle = try await profile.answer(request.id, revoked: false)
        #expect(idle.availableUpdate == id)
        #expect(await profile.discover() == .ready(idle))
        let newer = try await profile.update(instance: id)
        #expect(newer.managedInstance != nil && newer.managedInstance != id && !newer.updateAvailable)
        #expect(try await profile.ensure() == newer)
        await #expect(throws: HelperFailure.changed) { try await profile.update(instance: id) }
        #expect(await profile.discover() == .ready(newer))
    }

    @MainActor @Test(.dependency(\.continuousClock, ScriptClock()))
    func oppositeDecisionInSecondObserverRefreshesWithoutAReceipt() async throws {
        func submit(_ request: AccessState.Request, to session: AccessSession) async throws {
            session.send(.request(request))
            try #require(session.state.pending == request)
            let deadline = ContinuousClock.now + .seconds(2)
            while session.state.pending != nil && ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(10))
            }
            try #require(session.state.pending == nil)
        }

        for allow in [true, false] {
            let initial = AccessSample.approval.report
            let id = try #require(initial.approval?.id)
            let client = AccessClient.sample(initial)
            let first = AccessSession(initial, client: client)
            let second = AccessSession(initial, client: client)
            try await submit(.decide(id, allow: allow), to: first)
            #expect(first.state.receipt == (allow ? "Allowed once" : "Denied"))
            #expect(second.state.report.approval?.id == id)
            try await submit(.decide(id, allow: !allow), to: second)
            #expect(second.state.report == first.state.report)
            #expect(second.state.report.approval == nil)
            #expect(second.state.receipt == nil)
        }
    }

    @Test func refusedAndStaleUpdatesDoNotReportSuccess() throws {
        let report = AccessSample.update.report
        var state = AccessState(report)
        let request = AccessState.Request.update(try #require(report.availableUpdate))
        guard case .run(let generation, _, _) = state.reduce(.request(request)) else {
            Issue.record("Expected an update effect")
            return
        }
        #expect(state.reduce(.request(request)) == nil)
        var different = AccessSample.current.report
        different.managedInstance = UUID()
        _ = state.reduce(.result(generation, different, confirmed: false))
        #expect(state.report == different && state.receipt == nil)
        _ = state.reduce(.replace(report))
        _ = state.reduce(.result(generation, different))
        #expect(state.report == report && state.receipt == nil)
    }
}
