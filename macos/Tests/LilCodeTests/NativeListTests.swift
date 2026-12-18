import AppKit
import Testing

@testable import LilCode

@MainActor
struct NativeListTests {
    private func find<T: NSView>(_ type: T.Type, in view: NSView) -> T? {
        if let match = view as? T { return match }
        for child in view.subviews {
            if let result = find(type, in: child) { return result }
        }
        return nil
    }

    @Test func commandSelectionFollowsSearchAndKeyboard() throws {
        _ = NSApplication.shared
        let root = Content(model: ConversationModel(client: MockClient()))
        let window = makeWindow(content: root, size: .init(width: 760, height: 550))
        defer { window.close() }
        window.makeFirstResponder(root.composer.editor)
        root.toggleCommands()
        let search = try #require(find(NSSearchField.self, in: root.palette))
        let table = try #require(find(NSTableView.self, in: root.palette))
        let field = try #require(search.currentEditor() as? NSTextView)
        #expect(table.numberOfRows == root.palette.results.count)
        #expect(table.selectedRow == 0)
        root.palette.move(-1)
        #expect(table.selectedRow == table.numberOfRows - 1)
        #expect(table.visibleRect.intersects(table.rect(ofRow: table.selectedRow)))
        field.insertText("account", replacementRange: NSRange(location: 0, length: 0))
        #expect(table.numberOfRows == 1 && table.selectedRow == 0)
        #expect(window.firstResponder === field)
        field.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(table.numberOfRows == 0 && root.palette.isHidden)
        #expect(window.firstResponder === root.composer.editor)
        #expect(!window.isVisible)
    }

    @Test func inspectorSelectionAndGroups() throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let root = Content(model: model)
        let window = makeWindow(content: root, size: .init(width: 1020, height: 660))
        defer { window.close() }
        model.perform(.select(model.threads[0].id))
        root.toggleChanges()
        let inspector = root.changes
        let list = inspector.list
        #expect(list.items.count == 4 && list.selectedID == list.items[1].id)
        #expect(list.items[0].role == .heading && list.items[2].role == .heading)
        list.activate(list.items[2].id)
        #expect(list.selectedID == list.items[1].id)
        list.activate(list.items[3].id)
        #expect(inspector.displayedPatch == MockClient.existing.patch)
        let patch = try #require(find(Reading.self, in: inspector))
        #expect(patch.isSelectable && !patch.isEditable)
        model.perform(.select(model.threads[1].id))
        #expect(list.items.isEmpty && list.selectedID == nil)
        model.perform(.select(model.threads[0].id))
        #expect(
            list.selectedID == .file(MockClient.existing.id)
                && inspector.displayedPatch == MockClient.existing.patch)
        #expect(!window.isVisible)
    }
}
