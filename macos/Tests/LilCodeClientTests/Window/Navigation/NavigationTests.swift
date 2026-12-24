import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient

@MainActor
@Suite(.dependency(\.continuousClock, ContinuousClock()), .dependency(\.uuid, .incrementing))
struct NavigationTests {
    @Test func projectDraftBecomesWorktreeThread() throws {
        let model = ConversationModel(client: MockClient())
        let first = model.project
        model.draft.text = "add coverage"
        model.perform(.location(.worktree))
        model.perform(.new(model.projects[1]))
        #expect(model.draft.text.isEmpty)
        #expect(model.draft.location == .local)
        model.draft.text = "other draft"
        model.perform(.new(first))
        #expect(model.draft.text == "add coverage")
        #expect(model.draft.location == .worktree)
        #expect(!model.canSend(model.draft.text))
        model.perform(.send)
        #expect(model.selected == nil && model.draft.text == "add coverage")
        model.perform(.access(.readOnly))
        #expect(model.canSend(model.draft.text))
        model.perform(.send)
        let item = try #require(model.current)
        #expect(item.title == "add coverage")
        #expect(item.draft.text.isEmpty)
        model.perform(.location(.local))
        #expect(model.draft.location == .worktree)
        model.perform(.stop)
        model.perform(.new(first))
        #expect(model.draft.text.isEmpty)
        #expect(model.draft.location == .local)
        model.perform(.new(model.projects[1]))
        #expect(model.draft.text == "other draft")
    }

    @Test func editingSurvivesRepeatedNavigation() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 990, height: 740))
        let editor = root.composer.editor
        window.makeFirstResponder(editor)
        let first = model.threads[0].id
        let second = model.threads[1].id
        model.perform(.select(first))
        editor.insertText("before 🪴 after", replacementRange: .init(location: 0, length: 0))
        editor.setSelectedRange(.init(location: 7, length: 2))
        #expect(model.draft.text == "before 🪴 after")
        let firstUndo = try #require(editor.undoManager)
        model.perform(.select(second))
        #expect(editor.string.isEmpty)
        #expect(editor.undoManager !== firstUndo)
        editor.insertText("other thread", replacementRange: .init(location: 0, length: 0))
        for _ in 0..<100 {
            root.sidebar.advance(-1)
            #expect(model.selected == first)
            #expect(window.firstResponder === editor)
            #expect(editor.string == "before 🪴 after")
            #expect(editor.selectedRange() == .init(location: 7, length: 2))
            root.sidebar.advance(1)
            #expect(model.selected == second)
            #expect(editor.string == "other thread")
        }
        editor.breakUndoCoalescing()
        editor.undoManager?.undo()
        #expect(model.draft.text.isEmpty)
        model.perform(.select(first))
        #expect(editor.undoManager === firstUndo)
        #expect(editor.string == "before 🪴 after")
        #expect(!window.isVisible)
    }

    @Test func rejectInvalidAndBlank() {
        let model = ConversationModel(client: MockClient())
        let count = model.threads.count
        model.perform(.select(UUID()))
        model.perform(.new("unknown"))
        model.draft.text = "  \n\t "
        model.perform(.send)
        #expect(model.selected == nil)
        #expect(model.threads.count == count)
        #expect(model.project == model.projects[0])
    }
}
