import AppKit
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor struct ServerAccessGuideTests {
    @Test func examplesUseIndependentInteractiveAccessPanels() async throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: NSSize(width: 850, height: 590), story: .serverAccess)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let samples = AccessSample.allCases
        let views = gallery.stage.sections.compactMap { $0.example.view as? ServerAccessView }
        try #require(views.count == samples.count)
        #expect(gallery.jump.itemArray.dropFirst().map(\.title) == samples.map(\.rawValue))
        for i in samples.indices {
            let item = try #require(gallery.jump.item(at: i + 1))
            #expect(NSApp.sendAction(try #require(item.action), to: item.target, from: item))
            gallery.layoutSubtreeIfNeeded()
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
        let approval = try panel(.approval)
        let revoked = try panel(.revoked)
        let denied = try panel(.denied)
        #expect(denied.check.sendAction(denied.check.action, to: denied.check.target))
        #expect(approval.deny.sendAction(approval.deny.action, to: approval.deny.target))
        #expect(!approval.allow.isEnabled && !approval.deny.isEnabled)
        #expect(revoked.allow.sendAction(revoked.allow.action, to: revoked.allow.target))
        try await Task.sleep(for: .milliseconds(350))
        #expect(denied.title.stringValue.contains("Connected"))
        #expect(approval.title.stringValue.contains("Denied") && approval.allow.isHidden)
        #expect(revoked.title.stringValue == "Access denied")
        #expect(!revoked.allow.isEnabled && !revoked.deny.isEnabled)
        gallery.resetPreview()
        let fresh = try #require(
            gallery.stage.sections.compactMap { $0.example.view as? ServerAccessView }
                .first(where: { !$0.allow.isHidden }))
        #expect(fresh !== approval && fresh.allow.isEnabled)
        gallery.choose(.transcript)
        #expect(gallery.jump.itemArray.dropFirst().map(\.title) == ComponentStory.transcript.variants)
        gallery.choose(.accounts)
        #expect(gallery.jump.isHidden)
    }
}
