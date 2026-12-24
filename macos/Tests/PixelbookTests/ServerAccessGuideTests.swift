import AppKit
import Clocks
import Dependencies
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor struct ServerAccessGuideTests {
    @Test(.dependency(\.continuousClock, TestClock<Duration>()))
    func examplesUseIndependentInteractiveAccessPanels() async throws {
        @Dependency(\.continuousClock, as: TestClock<Duration>.self) var clock
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: NSSize(width: 850, height: 590), story: .serverAccess)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let samples = AccessSample.allCases
        let views = gallery.stage.sections.compactMap { $0.example.view as? ServerAccessView }
        try #require(views.count == samples.count)
        #expect(gallery.showsInspector && !gallery.inspector.isHidden)
        let contents = gallery.inspector.list
        #expect(contents.items.map(\.title) == samples.map(\.rawValue))
        for i in samples.indices {
            contents.activate(i)
            gallery.layoutSubtreeIfNeeded()
            #expect(contents.selectedID == i)
            let view = views[i]
            #expect(view.visibleRect.height >= view.frame.height - 1)
            #expect(!view.detail.stringValue.isEmpty)
            #expect(view.check.isEnabled)
            #expect(view.allow.isHidden == (samples[i].report.approval == nil))
        }
        func panel(_ sample: AccessSample) throws -> ServerAccessView {
            let index = try #require(samples.firstIndex(of: sample))
            gallery.stage.reveal(index)
            return views[index]
        }
        let update = try panel(.update)
        let busy = try panel(.busy)
        let approval = try panel(.approval)
        #expect(approval.allow.role == .primary && approval.deny.role == .destructive)
        #expect(approval.allow.keyEquivalent.isEmpty && approval.deny.keyEquivalent.isEmpty)
        #expect(update.check.title == "Try update")
        #expect(busy.check.title == "Check again" && approval.check.title == "Check again")
        #expect(update.check.sendAction(update.check.action, to: update.check.target))
        #expect(!update.check.isEnabled && update.check.title == "Updating…")
        let revoked = try panel(.revoked)
        let denied = try panel(.denied)
        #expect(denied.check.sendAction(denied.check.action, to: denied.check.target))
        #expect(approval.deny.sendAction(approval.deny.action, to: approval.deny.target))
        #expect(!approval.allow.isEnabled && !approval.deny.isEnabled)
        #expect(revoked.allow.sendAction(revoked.allow.action, to: revoked.allow.target))
        let pending = [update, approval, denied, revoked]
        await clock.advance(by: .milliseconds(249))
        #expect(pending.allSatisfy { !$0.check.isEnabled })
        #expect(busy.check.isEnabled)
        // Each request sleeps once, starting in a different task. Advance
        // the sample delay directly so TestClock.run's wall-time cutoff
        // cannot cancel pending replies on a busy Mac.
        let deadline = ContinuousClock.now + .seconds(3)
        await clock.advance(by: .milliseconds(1))
        while pending.contains(where: { !$0.check.isEnabled }) {
            try #require(ContinuousClock.now < deadline)
            await clock.advance(by: .milliseconds(250))
        }
        try await clock.checkSuspension()
        #expect(update.title.stringValue == "Connected · Updated")
        #expect(update.check.isEnabled && update.check.title == "Check again")
        #expect(busy.title.stringValue == "Update waiting")
        #expect(approval.check.title == "Try update")
        #expect(denied.title.stringValue.contains("Connected"))
        #expect(approval.title.stringValue.contains("Denied") && approval.allow.isHidden)
        #expect(revoked.title.stringValue == "Access denied")
        #expect(!revoked.allow.isEnabled && !revoked.deny.isEnabled)
        #expect(approval.check.sendAction(approval.check.action, to: approval.check.target))
        let approvalIndex = try #require(samples.firstIndex(of: .approval))
        try #require(gallery.stage.sections[approvalIndex].resetButton).invoke()
        await clock.advance(by: .milliseconds(250))
        try await clock.checkSuspension()
        #expect(approval.title.stringValue == "Update available")
        #expect(approval.check.title == "Try update")
        let refreshed = gallery.stage.sections.compactMap { $0.example.view as? ServerAccessView }
        let updateIndex = try #require(samples.firstIndex(of: .update))
        #expect(refreshed[updateIndex] === update && update.check.title == "Check again")
        let fresh = refreshed[approvalIndex]
        #expect(fresh !== approval && fresh.allow.isEnabled)
        gallery.choose(.transcript)
        #expect(contents.items.map(\.title) == ComponentStory.transcript.variants)
        gallery.choose(.accounts)
        #expect(contents.items.map(\.title) == ComponentStory.accounts.variants)
    }
}
