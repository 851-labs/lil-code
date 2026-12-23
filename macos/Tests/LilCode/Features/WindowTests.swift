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
        defer { window.close() }
        let editor = root.composer.editor
        #expect(!window.isVisible)
        #expect(root.transcript.canvas.isHidden)
        #expect(!root.transcript.scroll.isAccessibilityElement())
        let home = root.composer.frame
        let viewport = root.transcript.frame
        let frame = try #require(root.superview)
        func checkHit(_ control: NSButton) {
            let middle = NSPoint(x: control.bounds.midX, y: control.bounds.midY)
            let point = control.convert(middle, to: frame.superview)
            let hit = frame.hitTest(point)
            #expect(hit === control)
        }
        checkHit(root.sidebar.toggle)
        #expect(root.changes == nil)
        model.perform(.select(model.threads[0].id))
        root.layoutSubtreeIfNeeded()
        #expect(root.changes == nil)
        let button = try #require(root.inspectorButton)
        checkHit(button)
        #expect(!root.transcript.canvas.isHidden && root.transcript.frame == viewport)
        #expect(root.transcript.scroll.isAccessibilityElement())
        #expect(root.composer.frame.minY > home.maxY)
        #expect(root.composer.editor === editor)
        model.perform(.new(model.project))
        root.layoutSubtreeIfNeeded()
        #expect(root.changes == nil && root.inspectorButton == nil && button.superview == nil)
        #expect(root.composer.frame == home)
        #expect(root.composer.editor === editor)
        model.perform(.select(model.threads[1].id))
        root.layoutSubtreeIfNeeded()
        #expect(root.inspectorButton === button && root.changes == nil)
        checkHit(button)
    }
}
