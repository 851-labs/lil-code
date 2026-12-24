import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct PaletteTests {
    @Test func keyboardAndSearch() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let content = Content(model: model)
        let window = makeWindow(content: content, size: CGSize(width: 920, height: 620))
        defer { window.close() }
        let palette = content.palette
        let editor = content.composer.editor
        window.makeFirstResponder(editor)
        editor.insertText("retain", replacementRange: NSRange(location: 0, length: 0))
        content.toggleCommands()
        #expect(!palette.isHidden)
        #expect(window.firstResponder !== editor)
        palette.move(-1)
        #expect(palette.selected == palette.results.count - 1)
        palette.move(1)
        #expect(palette.selected == 0)
        palette.filter("no results here")
        palette.execute()
        #expect(!palette.isHidden)
        #expect(palette.results.isEmpty)
        palette.dismiss()
        #expect(window.firstResponder === editor)
        #expect(editor.string == "retain")
        content.toggleCommands()
        palette.filter("workTree")
        #expect(palette.results.count == 1)
        palette.execute()
        #expect(palette.isHidden)
        #expect(model.draft.location == .worktree)
        content.toggleCommands()
        palette.filter("atlas  thread")
        #expect(palette.results.isEmpty)
        palette.execute()
        #expect(!palette.isHidden && model.project == "lil-code")
        palette.dismiss()
        content.context.project.choose("folder:atlas")
        #expect(model.project == "atlas" && editor.string == "retain")
        #expect(model.draft.location == .local && model.draft.access == .none)
        model.perform(.select(model.threads[0].id))
        content.toggleCommands()
        palette.filter("worktree")
        #expect(palette.results.isEmpty)
        palette.dismiss()
        #expect(!window.isVisible)
    }
}
