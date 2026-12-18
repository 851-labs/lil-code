import AppKit
import LilCodeUI
import Testing

@testable import LilCode

@MainActor
struct InteractionTests {
    private func allViews(_ view: NSView) -> [NSView] {
        [view] + view.subviews.flatMap { allViews($0) }
    }

    @Test func menusAndNativeEditing() throws {
        _ = NSApplication.shared
        let app = Application()
        app.prepare(size: .init(width: 1050, height: 730))
        let menu = app.makeMenus()
        let window = try #require(app.window)
        let editor = app.root.composer.editor
        let model = app.model
        window.makeFirstResponder(editor)
        func key(_ text: String, _ code: UInt16, extra: NSEvent.ModifierFlags = []) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: extra.union(.command),
                    timestamp: 0, windowNumber: window.windowNumber, context: nil, characters: text,
                    charactersIgnoringModifiers: text, isARepeat: false, keyCode: code))
            #expect(menu.performKeyEquivalent(with: event))
        }
        try key("k", 40)
        #expect(!app.root.palette.isHidden)
        let field = try #require(window.firstResponder as? NSTextView)
        field.insertText("account", replacementRange: NSRange(location: 0, length: 0))
        #expect(app.root.palette.results.first?.title == "Manage accounts")
        field.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(app.settings.content.section == .accounts)
        let existing = try #require(app.settings.window)
        try key(",", 43)
        #expect(app.settings.window === existing)
        try key("]", 30)
        #expect(model.selected == model.threads.first?.id)
        try key("d", 2, extra: .shift)
        #expect(!app.root.changes.isHidden)
        try key("n", 45)
        #expect(model.selected == nil)
        #expect(app.root.changes.isHidden)
        #expect(window.firstResponder === editor)
        editor.insertText("Turn", replacementRange: .init(location: 0, length: 0))
        try key("\r", 36)
        #expect(model.current?.phase == .streaming)
        try key(".", 47)
        #expect(app.settings.window === existing)
        #expect(model.current?.phase == .streaming)
        try key(".", 47, extra: .control)
        #expect(model.current?.phase == .idle)
        try key("2", 19, extra: .option)
        #expect(model.project == "lil-mux")
        #expect(!window.isVisible)
    }

    @Test func multilineAndMarkedText() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 760, height: 540))
        let editor = root.composer.editor
        window.makeFirstResponder(editor)
        editor.setMarkedText(
            "に", selectedRange: NSRange(location: 1, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(editor.hasMarkedText())
        model.perform(.access(.readOnly))
        #expect(editor.hasMarkedText())
        root.composer.send()
        #expect(model.selected == nil)
        editor.insertText("日本", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(!editor.hasMarkedText())
        let long = String(repeating: "\nFollow-up text", count: 15)
        editor.insertText(long, replacementRange: editor.selectedRange())
        root.layoutSubtreeIfNeeded()
        #expect(model.draft.text == "日本" + long)
        #expect(root.composer.height > 150)
        #expect(root.composer.frame.minY > 140)
        #expect(editor.enclosingScrollView!.documentVisibleRect.maxY > 150)
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        root.layoutSubtreeIfNeeded()
        #expect(model.current?.phase == .streaming)
        #expect(root.composer.height == 104)
        #expect(editor.string.isEmpty)
        model.perform(.stop)
        #expect(!window.isVisible)
    }

    @Test func collapsedRequestsStayVisible() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1180, height: 810))
        defer { window.close() }
        let list = try #require(allViews(root.sidebar).compactMap { $0 as? NSTableView }.first)
        func row(_ name: String) -> Int? {
            (0..<list.numberOfRows).first {
                (list.view(atColumn: 0, row: $0, makeIfNecessary: true) as? NSTableCellView)?.textField?
                    .stringValue == name
            }
        }
        let disclosure = try #require(
            allViews(list).compactMap { $0 as? NSButton }.first { $0.toolTip == "Collapse lil-code" })
        #expect(disclosure.isTransparent)
        #expect(row("Simplify the composer") != nil)
        disclosure.performClick(nil)
        root.layoutSubtreeIfNeeded()
        #expect(row("Simplify the composer") == nil)
        let waiting = try #require(row("Cover sidebar shortcuts"))
        list.selectRowIndexes(IndexSet(integer: waiting), byExtendingSelection: false)
        #expect(!root.transcript.footer.isHidden)
        #expect(root.transcript.follow)
        #expect(!allViews(root.sidebar).contains { $0 is NSSearchField })
        #expect(row("Accounts") == nil)
        #expect(!root.paletteActions().contains { $0.title == "Search threads" })
        #expect(window.firstResponder === root.composer.editor)
        #expect(row("Cover sidebar shortcuts") == list.selectedRow)
        let project = try #require(row("atlas"))
        let cell = try #require(list.view(atColumn: 0, row: project, makeIfNecessary: true) as? SidebarCell)
        let plus = try #require(
            allViews(cell).compactMap { $0 as? NSButton }.first { $0.toolTip == "New thread in atlas" })
        #expect(plus.isHidden)
        cell.setHovered(true)
        cell.layoutSubtreeIfNeeded()
        #expect(!plus.isHidden)
        plus.performClick(nil)
        #expect(model.project == "atlas" && model.selected == nil)
        #expect(list.selectedRow == row("New thread"))
        #expect(!window.isVisible)
    }

    @Test func paletteEscapeAndKeyboardSelection() throws {
        _ = NSApplication.shared
        let root = Content(model: ConversationModel(client: MockClient()))
        let window = makeWindow(content: root, size: .init(width: 820, height: 620))
        window.makeFirstResponder(root.composer.editor)
        root.toggleCommands()
        let field = try #require(window.firstResponder as? NSTextView)
        field.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(root.palette.selected == 1)
        field.doCommand(by: #selector(NSResponder.moveUp(_:)))
        #expect(root.palette.selected == 0)
        field.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(root.palette.isHidden)
        #expect(window.firstResponder === root.composer.editor)
        #expect(!window.isVisible)
    }

    @Test func accessibilityAndControlHitAreas() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1220, height: 840))
        for select in [nil, model.threads[0].id, model.threads[2].id] {
            if let select { model.perform(.select(select)) }
            root.layoutSubtreeIfNeeded()
            let sourceList = try #require(allViews(root.sidebar).compactMap { $0 as? NSTableView }.first)
            for row in 0..<sourceList.numberOfRows {
                let cell = try #require(
                    sourceList.view(atColumn: 0, row: row, makeIfNecessary: true) as? NSTableCellView)
                #expect(cell.accessibilityLabel()?.isEmpty == false)
                #expect(cell.toolTip?.isEmpty == false)
                #expect(sourceList.bounds.contains(cell.convert(cell.bounds, to: sourceList)))
            }
            sourceList.layoutSubtreeIfNeeded()
            let buttons = allViews(root).compactMap { $0 as? NSButton }.filter {
                !$0.isHiddenOrHasHiddenAncestor && $0.isEnabled && !$0.visibleRect.isEmpty
                    && ($0 is Tool || $0 is GlassButton || $0.isDescendant(of: root.sidebar))
            }
            #expect(buttons.count >= model.projects.count + 2)
            for button in buttons {
                #expect(button.accessibilityLabel()?.isEmpty == false)
                #expect(button.toolTip?.isEmpty == false)
                let center = CGPoint(x: button.bounds.midX, y: button.bounds.midY)
                let frame = try #require(root.superview)
                let hit = frame.hitTest(button.convert(center, to: frame.superview))
                #expect(
                    hit === button || hit?.isDescendant(of: button) == true, "\(button.toolTip ?? button.title)")
            }
        }
        #expect(!window.isVisible)
    }
}
