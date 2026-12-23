import Clocks
import Dependencies
import Foundation
import Testing

@testable import LilCodeLive

@MainActor struct WindowDraftTimingTests {
    @Test func editsReplaceOnlyTheirOwnWindowTimerAndFlushCancelsIt() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let clock = TestClock()
        let store = fixture.store
        let (a, b) = withDependencies {
            $0.continuousClock = clock
        } operation: {
            (
                WindowDrafts(.init(), store: store, scope: fixture.scope),
                WindowDrafts(.init(), store: store, scope: fixture.scope)
            )
        }

        a.edit(SavedDraft(text: "first"), in: nil)
        b.edit(SavedDraft(text: "independent"), in: nil)
        await clock.advance(by: .milliseconds(200))
        a.edit(SavedDraft(text: "latest"), in: nil)
        await clock.advance(by: .milliseconds(49))
        #expect(try await store.load(fixture.scope).isEmpty)
        await clock.advance(by: .milliseconds(1))
        let deadline = ContinuousClock.now + .seconds(2)
        while try await store.load(fixture.scope).isEmpty {
            try #require(ContinuousClock.now < deadline)
            await Task.yield()
        }
        #expect(try await store.load(fixture.scope) == [b.value])

        // The explicit barrier before send, quit or update cannot wait for another tick.
        try await a.flush()
        try await clock.checkSuspension()
        #expect(try await store.load(fixture.scope) == [b.value, a.value])
        #expect(a.value.fresh.text == "latest")
    }
}
