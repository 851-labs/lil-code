import AppKit
import Testing

@testable import LilCode
@testable import LilCodeUI

@MainActor
struct PanelTests {
    private func verifyButtons(_ root: Content) throws {
        let frame = try #require(root.superview)
        #expect(root.sidebar.toggle.frame.minX == 90)
        #expect(root.changes.close.frame.maxX == root.bounds.maxX - 12)
        #expect(root.subviews.compactMap { $0 as? GlassButton }.count == 2)
        for button in [root.sidebar.toggle, root.changes.close] {
            #expect(button.frame.size == CGSize(width: 36, height: 36))
            #expect(button.image != nil && !button.isHiddenOrHasHiddenAncestor)
            #expect(button.toolTip?.isEmpty == false)
            #expect(button.accessibilityLabel()?.isEmpty == false)
            if #available(macOS 26, *) {
                #expect(button.bezelStyle == .glass && button.borderShape == .circle)
            } else {
                #expect(button.bezelStyle == .circular)
            }
            let point = button.convert(CGPoint(x: 18, y: 18), to: frame.superview)
            let hit = frame.hitTest(point)
            #expect(hit === button || hit?.isDescendant(of: button) == true, "\(button.toolTip ?? "") at \(point)")
        }
    }

    @Test func materialAndSmallRowsWithBothPanesOpenOrClosed() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1200, height: 810))
        defer { window.close() }
        #expect(!window.isVisible && !window.isOpaque && window.backgroundColor == .clear)
        try verifyButtons(root)
        root.changes.close.invoke()
        #expect(root.reviewing && root.changes.displayedPatch.isEmpty)
        #expect(!root.changes.isHidden && root.transcript.isHidden)
        root.changes.close.invoke()
        model.perform(.select(model.threads[0].id))
        root.layoutSubtreeIfNeeded()
        for pane in [root.sidebar as MaterialPane, root.changes] {
            let material = try #require(pane.subviews.compactMap { $0 as? PanelBackdrop }.first)
            #expect(material.blendingMode == .behindWindow)
            #expect(material.material == .sidebar)
            #expect(pane.fill == .clear)
        }
        let list = try #require(
            root.sidebar.subviews.compactMap { $0 as? NSScrollView }.first?.documentView as? NSTableView)
        #expect(list.style == .plain && list.selectionHighlightStyle == .none)
        func row(_ name: String) -> Int? {
            (0..<list.numberOfRows).first {
                (list.view(atColumn: 0, row: $0, makeIfNecessary: true) as? NSTableCellView)?.textField?
                    .stringValue == name
            }
        }
        let thread = try #require(row(model.threads[0].title))
        let folder = try #require(row(model.project))
        #expect(list.selectedRow == thread)
        #expect(list.rect(ofRow: thread).height == 41 && list.rect(ofRow: folder).height == 27)
        let normal = try #require(row("Simplify the composer"))
        #expect(list.rect(ofRow: normal).height == 27)
        for index in [thread, folder, normal] {
            let cell = try #require(list.view(atColumn: 0, row: index, makeIfNecessary: true) as? SidebarCell)
            cell.layoutSubtreeIfNeeded()
            #expect(cell.imageView?.frame.minX == (index == normal ? 28 : 20))
        }
        #expect(root.sidebar.frame.width == Sidebar.defaultWidth)
        try verifyButtons(root)
        root.changes.close.invoke()
        #expect(!root.changes.isHidden && !root.sidebar.isHidden)
        try verifyButtons(root)
        root.sidebar.toggle.invoke()
        #expect(!root.changes.isHidden && root.sidebar.isHidden)
        try verifyButtons(root)
        root.changes.close.invoke()
        #expect(root.changes.isHidden && root.sidebar.isHidden)
        try verifyButtons(root)
        root.sidebar.toggle.invoke()
        #expect(root.changes.isHidden && !root.sidebar.isHidden)
        try verifyButtons(root)
    }

    @Test func compactSwapAndReversalPreserveAnchorAndSelection() throws {
        _ = NSApplication.shared
        let client = ControlledClient()
        var item = Conversation(project: "lil-code", title: "History")
        item.entries = (0..<300).map {
            Entry(.reply("Message \($0). " + String(repeating: "More words. ", count: 8)))
        }
        client.history = [item]
        let root = Content(model: ConversationModel(client: client))
        let window = makeWindow(content: root, size: CGSize(width: 810, height: 650))
        defer { window.close() }
        root.model.perform(.select(item.id))
        let editor = root.composer.editor
        window.makeFirstResponder(editor)
        editor.insertText("A draft in progress", replacementRange: editor.selectedRange())
        editor.setSelectedRange(NSRange(location: 2, length: 5))
        root.transcript.scroll.contentView.scroll(to: CGPoint(x: 0, y: 4800))
        let anchor = try #require(root.transcript.anchor)
        let original = root.motion.value
        let inspector = CGPoint(x: 0, y: 300)
        root.motion.beginSlide(to: inspector, at: 2)
        for frame in 0...32 {
            let time = 2 + Double(frame) / 100
            root.motion.advance(to: time, reduceMotion: false)
            if frame == 7 {
                let partial = root.motion.value
                #expect(partial.x > 0 && partial.x < original.x)
                #expect(partial.y > 0 && partial.y < inspector.y)
                root.motion.beginSlide(to: original, at: time)
                root.motion.advance(to: time, reduceMotion: false)
                #expect(root.motion.value == partial)
            }
            root.layoutSubtreeIfNeeded()
            #expect(root.composer.frame.width >= 390)
            try verifyButtons(root)
            #expect(root.transcript.anchor?.id == anchor.id)
            #expect(root.transcript.anchor?.offset == anchor.offset)
        }
        #expect(root.motion.value == original)
        root.motion.beginSlide(to: inspector, at: 3)
        root.motion.advance(to: 3.01, reduceMotion: true)
        #expect(root.motion.value == inspector)
        root.toggleChanges()
        #expect(root.sidebar.isHidden && !root.changes.isHidden)
        root.motion.beginSlide(to: original, at: 4)
        root.motion.advance(to: 4.04, reduceMotion: false)
        #expect(root.motion.value != original && root.motion.value != inspector)
        window.setContentSize(CGSize(width: 1220, height: 710))
        root.layoutSubtreeIfNeeded()
        #expect(!root.sidebar.isHidden && !root.changes.isHidden)
        window.setContentSize(window.minSize)
        root.layoutSubtreeIfNeeded()
        #expect(root.sidebar.isHidden && !root.changes.isHidden)
        root.preferences.panelAnimations = false
        root.toggleSidebar()
        #expect(root.motion.value == root.motion.target)
        #expect(!root.sidebar.isHidden && root.changes.isHidden)
        #expect(root.transcript.anchor?.id == anchor.id && root.transcript.anchor?.offset == anchor.offset)
        #expect(window.firstResponder === editor)
        #expect(root.composer.editor === editor)
        #expect(
            editor.string == "A draft in progress" && editor.selectedRange() == NSRange(location: 2, length: 5))
        #expect(!window.isVisible)
    }

    @Test func paletteAndToolbarUseTheCurrentShortcuts() throws {
        _ = NSApplication.shared
        let root = Content(model: ConversationModel(client: MockClient()))
        let window = makeWindow(content: root, size: CGSize(width: 1030, height: 700))
        defer { window.close() }
        root.model.perform(.select(root.model.threads[2].id))
        let commands = root.paletteActions()
        #expect(commands.first { $0.title == "Settings…" }?.hint == "⌘.")
        #expect(commands.first { $0.title == "Stop current turn" }?.hint == "⌃⌘.")
        #expect(commands.first { $0.title == "Show inspector" }?.hint == "⇧⌘D")
        #expect(!commands.contains { $0.hint == "⌘F" })
        #expect(root.sidebar.toggle.toolTip?.contains("⌃⌘S") == true)
        #expect(root.changes.close.toolTip?.contains("⇧⌘D") == true)
        commands.first { $0.title == "Stop current turn" }?.run()
        #expect(root.model.current?.phase == .idle)
    }
}
