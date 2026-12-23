import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient

@MainActor
struct ChangesTests {
    @Test(.dependency(\.continuousClock, ScriptClock()), arguments: [true, false])
    func reviewChangesPerThread(allow: Bool) async throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1240, height: 800))
        let example = model.threads[0]
        let waiting = model.threads[2]
        model.perform(.select(example.id))
        root.toggleChanges()
        let inspector = try #require(root.changes)
        #expect(!inspector.isHidden)
        #expect(inspector.displayedPatch == MockClient.pinnedPatch.patch)
        inspector.choose(MockClient.existing.id)
        #expect(inspector.displayedPatch == MockClient.existing.patch)
        model.perform(.select(waiting.id))
        #expect(inspector.displayedPatch == MockClient.existing.patch)
        model.perform(.respond(waiting.id, MockClient.review, allow))
        try await eventually { model.current?.phase == .idle }
        #expect(model.current?.changes.count == (allow ? 2 : 1))
        #expect(
            inspector.displayedPatch
                == (allow ? MockClient.approvedPatch(MockClient.review).patch : MockClient.existing.patch))
        model.perform(.select(example.id))
        #expect(model.current?.changes == example.changes)
        #expect(inspector.displayedPatch == MockClient.existing.patch)
        root.startDraft()
        #expect(root.changes == nil && inspector.superview == nil)
        root.navigate(-1)
        #expect(root.model.selected == example.id)
        #expect(root.changes == nil && !root.reviewing)
        root.toggleChanges()
        let restored = try #require(root.changes)
        #expect(restored !== inspector)
        #expect(restored.displayedPatch == MockClient.existing.patch)
        model.perform(.select(model.threads[1].id))
        #expect(restored.displayedPatch.isEmpty)
        window.setContentSize(.init(width: 760, height: 540))
        root.layoutSubtreeIfNeeded()
        #expect(root.sidebar.isHidden)
        #expect(root.composer.frame.maxX < restored.frame.minX)
        root.toggleSidebar()
        #expect(!root.sidebar.isHidden)
        #expect(restored.isHidden)
        #expect(!window.isVisible)
    }
}
