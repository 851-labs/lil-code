import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct WindowTests {
    @Test func mountedEditor() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1160, height: 780))
        let editor = root.composer.editor
        #expect(!window.isVisible)
        #expect(root.transcript.canvas.isHidden)
        #expect(!root.transcript.scroll.isAccessibilityElement())
        let home = root.composer.frame
        let frame = try #require(root.superview)
        for control in [root.sidebar.toggle, root.changes.close] {
            let middle = NSPoint(x: control.bounds.midX, y: control.bounds.midY)
            let point = control.convert(middle, to: frame.superview)
            let hit = frame.hitTest(point)
            #expect(hit === control)
        }
        model.perform(.select(model.threads[0].id))
        root.layoutSubtreeIfNeeded()
        #expect(!root.transcript.canvas.isHidden)
        #expect(root.transcript.scroll.isAccessibilityElement())
        #expect(root.composer.frame.minY > home.maxY)
        #expect(root.composer.editor === editor)
        model.perform(.new(model.project))
        root.layoutSubtreeIfNeeded()
        #expect(root.composer.frame == home)
        #expect(root.composer.editor === editor)
    }
}
