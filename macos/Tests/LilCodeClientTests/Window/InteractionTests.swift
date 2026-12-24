import AppKit
import DependenciesTestSupport
import LilCodeFixtures
import Testing

@testable import LilCodeClient
@testable import LilCodeUI

@MainActor
@Suite(.dependency(\.continuousClock, ContinuousClock()), .dependency(\.uuid, .incrementing))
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
        let viewMenu = try #require(menu.items.compactMap(\.submenu).first { $0.title == "View" })
        let inspector = try #require(viewMenu.item(withTitle: "Toggle Inspector"))
        #expect(!app.validateMenuItem(inspector))
        #expect(!app.root.paletteActions().contains { $0.hint == Shortcut.inspector.hint })
        window.makeFirstResponder(editor)
        func key(_ text: String, _ code: UInt16, extra: NSEvent.ModifierFlags = [], handled: Bool = true) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: extra.union(.command),
                    timestamp: 0, windowNumber: window.windowNumber, context: nil, characters: text,
                    charactersIgnoringModifiers: text, isARepeat: false, keyCode: code))
            #expect(menu.performKeyEquivalent(with: event) == handled)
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
        try key("}", 30, extra: .shift)
        #expect(model.selected == model.threads.first?.id)
        #expect(app.validateMenuItem(inspector))
        try key("d", 2, extra: .shift)
        #expect(app.root.changes?.isHidden == false)
        try key("n", 45)
        #expect(model.selected == nil)
        #expect(app.root.changes == nil)
        #expect(!app.validateMenuItem(inspector))
        #expect(window.firstResponder === editor)
        editor.insertText("Turn", replacementRange: .init(location: 0, length: 0))
        try key("\r", 36)
        #expect(model.current?.phase == .streaming)
        #expect(app.root.inspectorButton != nil && app.validateMenuItem(inspector))
        try key(".", 47)
        #expect(app.settings.window === existing)
        #expect(model.current?.phase == .streaming)
        try key(".", 47, extra: .control)
        #expect(model.current?.phase == .idle)
        try key("2", 19, extra: .option, handled: false)
        #expect(model.project == "No Project")
        #expect(!window.isVisible)
    }

    @Test
    func onlyNewThreadOffersProjectChoicesInOneEditor() throws {
        _ = NSApplication.shared
        let workspace = ExampleWorkspace(sampleHistory: true)
        let app = Application(model: workspace.model)
        app.prepare(size: .init(width: 1240, height: 820))
        let window = try #require(app.window)
        defer { window.close() }
        let root = app.root
        let menu = app.makeMenus()
        let thread = try #require(menu.items.compactMap(\.submenu).first { $0.title == "Thread" })
        #expect(thread.item(withTitle: "New Thread in Current Project") == nil)
        let editor = root.composer.editor
        let folders = root.context.project
        let connection = try #require(root.model.connection)
        let handle = connection.send
        var newWindows = 0
        connection.send = { intent in
            if case .newWindow = intent { newWindows += 1 }
            handle(intent)
        }
        func press(_ text: String, _ code: UInt16, _ flags: NSEvent.ModifierFlags) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                    windowNumber: window.windowNumber, context: nil, characters: text,
                    charactersIgnoringModifiers: text, isARepeat: false, keyCode: code))
            #expect(menu.performKeyEquivalent(with: event))
        }
        #expect(!root.paletteActions().contains { $0.title.hasPrefix("New thread in ") })
        editor.insertText("Original reply", replacementRange: editor.selectedRange())
        folders.choose("add")
        #expect(connection.state.projects.isEmpty && root.context.isHidden)
        try press("n", 45, .command)
        #expect(!root.context.isHidden && folders.selectedID == "none")
        folders.choose("add")
        let project = try #require(folders.selectedID)
        #expect(project.hasPrefix("folder:"))
        editor.insertText("Project topic", replacementRange: editor.selectedRange())
        root.composer.send()
        #expect(root.inspectorButton != nil && root.context.isHidden)
        let chat = try #require(root.model.selected)
        try press("n", 45, .command)
        #expect(newWindows == 0 && folders.selectedID == "none")
        #expect(root.model.selected == nil && root.changes == nil && editor.string.isEmpty)
        #expect(root.model.draft.access == .none)
        let original = try #require(root.model.threads.first { $0.title == "Plan a trail map" })
        root.sidebar.list.activate(.thread(original.id))
        #expect(editor.string == "Original reply")
        root.actions.onPress(1)
        folders.choose(project)
        #expect(root.model.selected == nil && root.context.project.selectedID == project)
        root.model.perform(.access(.ask))
        editor.insertText("Project draft", replacementRange: editor.selectedRange())
        root.sidebar.list.activate(.thread(chat))
        #expect(root.model.selected == chat && editor.string.isEmpty)
        try press("n", 45, .command)
        #expect(folders.selectedID == "none" && editor.string.isEmpty)
        folders.choose(project)
        #expect(editor.string == "Project draft" && root.model.draft.access == .ask)
        #expect(window.firstResponder === editor)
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
        root.sidebar.groupBy(.project)
        let list = root.sidebar.list
        func row(_ name: String) -> SidebarRow.Item? {
            list.items.first { $0.title == name }?.id
        }
        let disclosure = try #require(
            allViews(list).compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "Collapse lil-code" })
        #expect(disclosure.isTransparent)
        #expect(row("Simplify the composer") != nil)
        disclosure.performClick(nil)
        root.layoutSubtreeIfNeeded()
        #expect(row("Simplify the composer") == nil)
        let waiting = try #require(row("Cover sidebar shortcuts"))
        list.activate(waiting)
        #expect(!root.transcript.footer.isHidden)
        #expect(root.transcript.follow)
        #expect(!allViews(root.sidebar).contains { $0 is NSSearchField })
        #expect(row("Accounts") == nil)
        #expect(!root.paletteActions().contains { $0.title == "Search threads" })
        #expect(window.firstResponder === root.composer.editor)
        #expect(row("Cover sidebar shortcuts") == list.selectedID)
        let project = try #require(row("atlas"))
        let cell = try #require(list.row(for: project))
        cell.setHovered(true)
        cell.layoutSubtreeIfNeeded()
        #expect(!allViews(cell).contains { $0.accessibilityLabel() == "New thread in atlas" })
        #expect(list.selectedID == waiting)
        root.startDraft()
        root.context.project.choose("folder:atlas")
        #expect(model.project == "atlas" && model.selected == nil)
        #expect(list.selectedID == nil)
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
            let list = root.sidebar.list
            for item in list.items {
                let cell = try #require(list.row(for: item.id))
                #expect(cell.accessibilityLabel()?.isEmpty == false)
                #expect(cell.toolTip == nil && allViews(cell).allSatisfy { $0.toolTip == nil })
                #expect(list.documentVisibleRect.contains(cell.frame))
            }
            list.layoutSubtreeIfNeeded()
            let buttons = allViews(root).compactMap { $0 as? NSButton }.filter {
                !$0.isHiddenOrHasHiddenAncestor && $0.isEnabled && !$0.visibleRect.isEmpty
                    && ($0 is ActionButton || $0 is ToolbarPanelButton || $0.isDescendant(of: root.sidebar))
            }
            #expect(buttons.count >= model.projects.count + 2)
            for button in buttons {
                #expect(button.accessibilityLabel()?.isEmpty == false)
                if button.isDescendant(of: root.sidebar) {
                    #expect(button.toolTip == nil)
                } else {
                    #expect(button.toolTip?.isEmpty == false)
                }
                let center = CGPoint(x: button.bounds.midX, y: button.bounds.midY)
                let frame = try #require(root.superview)
                let hit = frame.hitTest(button.convert(center, to: frame.superview))
                #expect(
                    hit === button || hit?.isDescendant(of: button) == true,
                    "\(button.accessibilityLabel() ?? button.title)")
            }
        }
        #expect(!window.isVisible)
    }
}
