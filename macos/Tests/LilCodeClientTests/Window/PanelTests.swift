import AppKit
import LilCodeFixtures
import Testing

@testable import LilCodeClient
@testable import LilCodeUI

@MainActor
struct PanelTests {
    private func verifyButtons(_ root: Content) throws {
        // The toolbar belongs to the window and is outside the content subtree.
        let window = try #require(root.window)
        window.layoutIfNeeded()
        let frame = try #require(root.superview)
        let toggle = root.sidebar.toggle
        let actions = root.actions
        let position = toggle.convert(toggle.bounds, to: root)
        let group = actions.convert(actions.bounds, to: root)
        let slot = try #require(root.window?.toolbar?.items.first?.view)
        #expect(toggle.isDescendant(of: slot))
        #expect(root.window?.toolbar?.items.dropFirst().first?.view === root.actionView)
        if #available(macOS 26, *) {
            #expect(window.toolbar?.visibleItems?.last?.view === root.toolbarTitle)
            #expect(!window.titlebarAppearsTransparent)
        }
        #expect(actions.trackingMode == .momentary && actions.segmentDistribution == .fillEqually)
        if #available(macOS 26, *) {
            #expect(root.actionView is NSGlassEffectView)
            #expect(actions.cell?.isBordered == false)
            #expect(actions.controlSize == .extraLarge)
            #expect(position.minX == 96)
            let edge = max(position.maxX + 8 + SidebarActions.width, root.sidebar.frame.maxX - 8)
            #expect(group == CGRect(x: edge - SidebarActions.width, y: 8, width: SidebarActions.width, height: 36))
            let segments = try #require(actions.cell?.accessibilityChildren() as? [NSAccessibilityProtocol])
            try #require(segments.count == 2)
            for (index, segment) in segments.enumerated() {
                let rect = actions.convert(window.convertFromScreen(segment.accessibilityFrame()), from: nil)
                #expect(abs(rect.minX - CGFloat(index) * group.width / 2) <= 1)
                #expect(abs(rect.width - group.width / 2) <= 1)
            }
        }
        for x in [0.5, actions.bounds.width / 4, 3 * actions.bounds.width / 4, actions.bounds.maxX - 0.5] {
            let point = actions.convert(CGPoint(x: x, y: actions.bounds.midY), to: frame.superview)
            let hit = try #require(frame.hitTest(point))
            #expect(hit === actions || hit.isDescendant(of: actions))
        }
        var buttons = [root.sidebar.toggle]
        if root.model.current != nil {
            let button = try #require(root.inspectorButton)
            #expect(button.frame.maxX == root.bounds.maxX - 12)
            buttons.append(button)
        } else {
            #expect(root.changes == nil)
        }
        #expect(group.midY == position.midY)
        for button in buttons {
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

    @Test func actionsFollowTheSidebarAcrossResizesAndCollapse() throws {
        _ = NSApplication.shared
        let root = Content(model: ConversationModel(client: MockClient()))
        let window = makeWindow(content: root, size: .init(width: 1240, height: 824))
        defer { window.close() }
        for width: CGFloat in [254, 390, 234, 220, 345] {
            root.divider.resize(width)
            try verifyButtons(root)
            root.toggleSidebar()
            try verifyButtons(root)
            root.toggleSidebar()
            try verifyButtons(root)
        }
    }

    @Test func connectedDraftKeepsTheWindowScrollEdgeInsideTheConversation() throws {
        _ = NSApplication.shared
        let workspace = ExampleWorkspace(firstRun: true)
        let root = Content(model: workspace.model)
        let window = makeWindow(content: root, size: CGSize(width: 760, height: 950))
        defer { window.close() }
        for width: CGFloat in [760, 1180] {
            window.setContentSize(CGSize(width: width, height: 950))
            for collapsed in [false, true] {
                try verifyButtons(root)
                let scroll = root.transcript.scroll
                let viewport = scroll.convert(scroll.bounds, to: root)
                let bar = root.backdrop.frame
                #expect(!scroll.isHiddenOrHasHiddenAncestor && !scroll.isAccessibilityElement())
                #expect(viewport.contains(bar) && viewport.width == bar.width)
                #expect(viewport.minY == 0 && viewport.minX == (collapsed ? 0 : root.divider.frame.midX))
                #expect(scroll.documentVisibleRect.minY == 0 && root.transcript.views.isEmpty)
                #expect(root.sidebar.isHidden == collapsed)
                if !collapsed {
                    #expect(root.sidebar.frame.minY == 0 && root.divider.frame.minY == 0)
                    #expect(root.sidebar.frame.maxX == bar.minX)
                    #expect(
                        root.context.frame.minY > root.composer.frame.maxY && root.context.frame.minX >= bar.minX)
                }
                root.toggleSidebar()
            }
            workspace.model.perform(.addProject)
        }
    }

    @Test(arguments: [760, 1240])
    func newThreadRemovesTheInspectorEvenDuringASlide(width: CGFloat) throws {
        _ = NSApplication.shared
        let workspace = ExampleWorkspace(sampleHistory: true)
        let root = Content(model: workspace.model)
        let window = try #require(makeWindow(content: root, size: CGSize(width: width, height: 720)) as? AppWindow)
        defer { window.close() }
        let first = try #require(root.model.current)
        #expect(root.changes == nil)
        let button = try #require(root.inspectorButton)
        #expect(window.toolbarControls.contains(button))
        button.invoke()
        let inspector = try #require(root.changes)
        #expect(inspector.close === button)
        #expect(window.toolbarControls.contains(inspector.divider))
        #expect(inspector.backdrop.usesSystemScrollEdge == root.backdrop.usesSystemScrollEdge)
        #expect(root.reviewing && !inspector.isHidden)
        #expect(root.sidebar.isHidden == (width == 760))
        root.motion.beginSlide(to: CGPoint(x: Sidebar.defaultWidth, y: 0), at: 1)
        root.motion.advance(to: 1.03, reduceMotion: false)
        #expect(root.motion.value.y > 0)
        let staleCommand = try #require(root.paletteActions().first { $0.hint == Shortcut.inspector.hint })
        root.actions.onPress(1)
        staleCommand.run()
        window.layoutIfNeeded()
        #expect(root.changes == nil && !root.reviewing)
        #expect(!window.toolbarControls.contains(inspector.close))
        #expect(!window.toolbarControls.contains(inspector.divider))
        #expect(root.motion.value.y == 0 && root.motion.target == root.motion.value)
        #expect(!root.sidebar.isHidden && root.backdrop.frame.maxX == root.bounds.maxX)
        #expect(root.composer.frame.midX == root.backdrop.frame.midX)
        #expect(window.firstResponder === root.composer.editor)
        root.model.perform(.select(first.id))
        #expect(root.changes == nil && !root.reviewing)
        try #require(root.inspectorButton).invoke()
        let restored = try #require(root.changes)
        #expect(restored !== inspector)
        #expect(root.reviewing && !restored.isHidden)
    }

    @Test func bothHeadersMeetOnTheSameBackingPixelThroughoutAResize() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1230, height: 817))
        defer { window.close() }
        model.perform(.select(model.threads[0].id))
        root.toggleChanges()
        let changes = try #require(root.changes)
        window.layoutIfNeeded()
        let inset = window.frame.height - window.contentLayoutRect.maxY
        #expect(window.toolbar?.displayMode == .iconOnly)
        #expect(ToolbarLayout(in: window).height == inset)
        for width: CGFloat in [315, 425, 440, 281] {
            changes.divider.resize(width)
            window.layoutIfNeeded()
            let bar = root.backdrop.frame
            let other = changes.backdrop
            let inspector = other.convert(other.bounds, to: root)
            #expect(bar.maxX == inspector.minX && bar.minY == inspector.minY)
            #expect(bar.maxY == inset && root.transcript.frame.minY == 0)
            #expect(root.transcript.toolbarHeight == inset && root.transcript.scroll.scrollerInsets.top == inset)
            #expect(root.backdrop.separator.endsAtSplitter && changes.divider.frame.midX == bar.maxX)
            let label = changes.title
            let title = label.convert(label.bounds, to: root)
            #expect(!label.isHidden && title.minX == inspector.minX + 16)
            #expect(title.maxX == changes.close.frame.minX - 12)
            #expect(title.midY == bar.midY + 1)
            if #available(macOS 26, *) {
                #expect(label.isDescendant(of: root.toolbarTitle))
                #expect(root.toolbarTitle.convert(root.toolbarTitle.bounds, to: root).contains(title))
            }
            #expect(
                changes.close.frame.midY
                    == root.actions.convert(root.actions.bounds, to: root).midY)
            #expect(changes.close.frame.midY == inset / 2)
        }
        root.toggleChanges()
        window.layoutIfNeeded()
        #expect(changes.title.isHidden)
        #expect(!root.backdrop.separator.endsAtSplitter && root.backdrop.frame.maxX == root.bounds.maxX)
    }

    @Test func threadAndInspectorFrostIndependentlyAndResetOnNewChat() throws {
        _ = NSApplication.shared
        let client = ControlledClient()
        var item = Conversation(project: "lil-code", title: "History")
        item.entries = (0..<60).map { Entry(.reply("Result \($0)")) }
        item.changes = (0..<30).map { FileChange(path: "File\($0).swift", patch: "+let x = 1") }
        client.history = [item]
        let root = Content(model: ConversationModel(client: client))
        let window = makeWindow(content: root, size: CGSize(width: 1240, height: 680))
        defer { window.close() }
        root.model.perform(.select(item.id))
        root.toggleChanges()
        window.layoutIfNeeded()
        let transcript = root.transcript
        let changes = try #require(root.changes)
        let files = changes.list
        let system = root.backdrop.usesSystemScrollEdge
        if #available(macOS 26, *) {
            #expect(system && changes.backdrop.usesSystemScrollEdge)
            let title = root.toolbarTitle.convert(root.toolbarTitle.bounds, to: root)
            #expect(title.minX <= root.backdrop.frame.minX && title.maxX > changes.frame.minX)
        } else {
            #expect(!system && !changes.backdrop.usesSystemScrollEdge)
        }
        #expect(transcript.follow && transcript.scroll.documentVisibleRect.minY > 0)
        #expect(root.backdrop.frost.isHidden == system)
        #expect(changes.backdrop.frost.isHidden)
        transcript.scroll.contentView.scroll(to: .zero)
        #expect(root.backdrop.frost.isHidden)
        let first = try #require(transcript.views[transcript.rows[0].id])
        #expect(first.convert(first.bounds, to: root).minY == root.backdrop.frame.maxY + 23)
        files.contentView.scroll(to: CGPoint(x: 0, y: 56))
        #expect(files.documentVisibleRect.minY == 56 && transcript.scroll.documentVisibleRect.minY == 0)
        #expect(root.backdrop.frost.isHidden && changes.backdrop.frost.isHidden == system)
        transcript.toLatest()
        #expect(root.backdrop.frost.isHidden == system && transcript.follow)
        #expect(transcript.scroll.documentVisibleRect.minY > 0 && files.documentVisibleRect.minY == 56)
        root.startDraft()
        #expect(root.backdrop.frost.isHidden && transcript.canvas.isHidden)
        #expect(transcript.scroll.documentVisibleRect.minY == 0)
        #expect(transcript.views.isEmpty && transcript.latest.isHidden)
    }

    @Test func materialAndSmallRowsWithBothPanesOpenOrClosed() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1200, height: 810))
        defer { window.close() }
        #expect(!window.isVisible && window.isOpaque && window.backgroundColor == .windowBackgroundColor)
        try verifyButtons(root)
        root.toggleChanges()
        #expect(!root.reviewing && root.changes == nil && root.transcript.canvas.isHidden)
        model.perform(.select(model.threads[0].id))
        root.layoutSubtreeIfNeeded()
        root.toggleChanges()
        let changes = try #require(root.changes)
        root.toggleChanges()
        for pane in [root.sidebar as MaterialPane, changes] {
            #expect(pane.content.isDescendant(of: pane))
            #expect(pane.content.bounds == pane.bounds)
            #expect(pane.fill == .clear)
        }
        root.sidebar.groupBy(.project)
        let list = root.sidebar.list
        #expect(!list.drawsBackground && list.scrollerStyle == .overlay)
        let thread = SidebarRow.Item.thread(model.threads[0].id)
        let folder = SidebarRow.Item.group(.project(model.project))
        let normal = try #require(list.items.first { $0.title == "Simplify the composer" }?.id)
        #expect(list.selectedID == thread)
        #expect(list.rect(for: thread)?.height == 41 && list.rect(for: folder)?.height == 27)
        #expect(list.rect(for: normal)?.height == 27)
        for id in [thread, folder, normal] {
            let cell = try #require(list.row(for: id))
            cell.layoutSubtreeIfNeeded()
            #expect(cell.icon.frame.minX == (id == normal ? 28 : 20))
        }
        #expect(root.sidebar.frame.width == Sidebar.defaultWidth)
        try verifyButtons(root)
        changes.close.invoke()
        #expect(!changes.isHidden && !root.sidebar.isHidden)
        try verifyButtons(root)
        root.sidebar.toggle.invoke()
        #expect(!changes.isHidden && root.sidebar.isHidden)
        try verifyButtons(root)
        changes.close.invoke()
        #expect(changes.isHidden && root.sidebar.isHidden)
        try verifyButtons(root)
        root.sidebar.toggle.invoke()
        #expect(changes.isHidden && !root.sidebar.isHidden)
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
        root.toggleChanges()
        let changes = try #require(root.changes)
        root.toggleChanges()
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
        #expect(root.sidebar.isHidden && !changes.isHidden)
        root.motion.beginSlide(to: original, at: 4)
        root.motion.advance(to: 4.04, reduceMotion: false)
        #expect(root.motion.value != original && root.motion.value != inspector)
        window.setContentSize(CGSize(width: 1220, height: 710))
        root.layoutSubtreeIfNeeded()
        #expect(!root.sidebar.isHidden && !changes.isHidden)
        window.setContentSize(window.minSize)
        root.layoutSubtreeIfNeeded()
        #expect(root.sidebar.isHidden && !changes.isHidden)
        root.preferences.panelAnimations = false
        root.toggleSidebar()
        #expect(root.motion.value == root.motion.target)
        #expect(!root.sidebar.isHidden && changes.isHidden)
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
        #expect(root.inspectorButton?.toolTip?.contains("⇧⌘D") == true)
        commands.first { $0.title == "Stop current turn" }?.run()
        #expect(root.model.current?.phase == .idle)
    }
}
