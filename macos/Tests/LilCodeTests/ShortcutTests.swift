import AppKit
import Testing

@testable import LilCode

@MainActor
struct ShortcutTests {
    @Test func everyShortcutIsDocumentedAndUniqueInItsWindow() {
        let documented = Shortcut.groups.flatMap { $0.1 }
        #expect(documented.count == Shortcut.allCases.count)
        for action in Shortcut.allCases {
            #expect(documented.contains { $0.0 == action.definition.title && $0.1 == action.description })
            #expect(Shortcut.Context.allCases.contains { Shortcut.commands(in: $0).contains(action) })
        }
        for context in Shortcut.Context.allCases {
            var keys = Set<String>()
            for binding in Shortcut.commands(in: context).flatMap({ $0.definition.keys }) {
                #expect(
                    keys.insert(binding.display).inserted, "Duplicate shortcut \(binding.display) in \(context)")
            }
        }
        #expect(Shortcut.previousItem.hint == "⇧⌘[")
        #expect(Shortcut.nextItem.hint == "⇧⌘]")
        #expect(Shortcut.back.hint == "⌘[" && Shortcut.forward.hint == "⌘]")
    }

    @Test func menusDistinguishSidebarStepsHistoryAndNumbers() throws {
        _ = NSApplication.shared
        let app = Application()
        app.prepare(size: .init(width: 1160, height: 760))
        let window = try #require(app.window)
        defer { window.close() }
        let menu = app.makeMenus()
        let model = app.model
        let root = app.root
        let ids = root.sidebar.visibleThreads
        let editor = root.composer.editor
        window.makeFirstResponder(editor)
        func press(_ text: String, _ code: UInt16, _ flags: NSEvent.ModifierFlags = []) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: flags.union(.command), timestamp: 0,
                    windowNumber: window.windowNumber, context: nil, characters: text,
                    charactersIgnoringModifiers: text, isARepeat: false, keyCode: code))
            #expect(menu.performKeyEquivalent(with: event), "Failed to handle \(text)")
        }
        try press("}", 30, .shift)
        #expect(model.selected == ids[0])
        try press("3", 20)
        #expect(model.selected == ids[2])
        try press("[", 33)
        #expect(model.selected == ids[0])
        try press("]", 30)
        #expect(model.selected == ids[2])
        try press("{", 33, .shift)
        #expect(model.selected == ids[1])
        try press("\u{f701}", 125, [.option, .function, .numericPad])
        #expect(model.selected == ids[2])
        try press("\u{f700}", 126, [.option, .function, .numericPad])
        #expect(model.selected == ids[1])
        root.sidebar.toggleGroup(.pinned)
        try press("1", 18)
        #expect(model.selected == ids[2])
        #expect(window.firstResponder === editor)
        #expect(!window.isVisible)
    }

    @Test func projectDraftAndThreadHistorySurviveRefreshAndBranching() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1150, height: 820))
        defer { window.close() }
        let editor = root.composer.editor
        let buttons = root.historyButtons
        let first = model.project
        let second = model.projects[1]
        let thread = model.threads[2].id
        window.makeFirstResponder(editor)
        #expect(!buttons.control.isEnabled(forSegment: 0) && !buttons.control.isEnabled(forSegment: 1))
        editor.insertText("first draft", replacementRange: .init(location: 0, length: 0))
        editor.setSelectedRange(.init(location: 0, length: 5))
        let undo = try #require(editor.undoManager)
        model.perform(.new(second))
        editor.insertText("second draft", replacementRange: .init(location: 0, length: 0))
        model.perform(.select(thread))
        model.perform(.select(thread))
        model.perform(.access(.readOnly))
        #expect(buttons.control.isEnabled(forSegment: 0) && !buttons.control.isEnabled(forSegment: 1))
        buttons.navigate(-1)
        #expect(model.selected == nil && model.project == second && editor.string == "second draft")
        root.refresh()
        #expect(root.history.canGoBack && root.history.canGoForward)
        buttons.navigate(-1)
        #expect(model.project == first && editor.string == "first draft")
        #expect(editor.selectedRange() == .init(location: 0, length: 5) && editor.undoManager === undo)
        #expect(!buttons.control.isEnabled(forSegment: 0) && buttons.control.isEnabled(forSegment: 1))
        let action = try #require(root.paletteActions().first { $0.hint == "⌘]" })
        action.run()
        #expect(model.project == second && editor.string == "second draft")
        model.perform(.select(model.threads[0].id))
        #expect(!root.history.canGoForward && !buttons.control.isEnabled(forSegment: 1))
        buttons.navigate(1)
        #expect(model.selected == model.threads[0].id)
        #expect(window.firstResponder === editor)
    }
}
