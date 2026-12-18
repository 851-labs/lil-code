import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct ChangesTests {
    @Test(arguments: [true, false])
    func reviewChangesPerThread(allow: Bool) async throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient(delay: .zero))
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1240, height: 800))
        let example = model.threads[0]
        let waiting = model.threads[2]
        model.perform(.select(example.id))
        root.toggleChanges()
        #expect(!root.changes.isHidden)
        #expect(root.changes.displayedPatch == MockClient.pinnedPatch.patch)
        root.changes.choose(MockClient.existing.id)
        #expect(root.changes.displayedPatch == MockClient.existing.patch)
        model.perform(.select(waiting.id))
        #expect(root.changes.displayedPatch == MockClient.existing.patch)
        model.perform(.respond(waiting.id, MockClient.review, allow))
        try await eventually { model.current?.phase == .idle }
        #expect(model.current?.changes.count == (allow ? 2 : 1))
        #expect(
            root.changes.displayedPatch
                == (allow ? MockClient.approvedPatch(MockClient.review).patch : MockClient.existing.patch))
        model.perform(.select(example.id))
        #expect(model.current?.changes == example.changes)
        #expect(root.changes.displayedPatch == MockClient.existing.patch)
        model.perform(.select(model.threads[1].id))
        #expect(root.changes.displayedPatch.isEmpty)
        window.setContentSize(.init(width: 760, height: 540))
        root.layoutSubtreeIfNeeded()
        #expect(root.sidebar.isHidden)
        #expect(root.composer.frame.maxX < root.changes.frame.minX)
        root.toggleSidebar()
        #expect(!root.sidebar.isHidden)
        #expect(root.changes.isHidden)
        #expect(!window.isVisible)
    }
}
