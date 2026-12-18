import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct ComboBoxTests {
    private let options = [
        ComboOption("a", "Main", symbol: "folder", detail: "Café", section: "Branches", keywords: "default"),
        ComboOption("b", "Release", section: "Branches"),
        ComboOption("c", "Main", section: "Worktrees"),
    ]

    private func host(_ panel: ComboPanel, size: NSSize = .init(width: 320, height: 240)) -> NSWindow {
        let window = NSWindow(
            contentRect: .init(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = panel
        window.layoutIfNeeded()
        panel.focusSearch()
        return window
    }

    @Test func selectionUsesIDsAndLeavesTheDisplayIndependent() throws {
        _ = NSApplication.shared
        let box = ComboBox("Branch", placeholder: "Search branches…")
        var selections = [String]()
        box.onSelect = { selections.append($0) }
        box.update(options, selected: "a")
        #expect(box.showsBorderOnlyWhileMouseInside)
        #expect(box.image != nil && box.imagePosition == .imageLeading)
        #expect(box.title == "Main" && box.selectedID == "a")
        box.title = "M"
        box.image = nil
        #expect(box.options == options && box.imagePosition == .noImage)
        let panel = box.panel
        let window = host(panel)
        defer { window.close() }
        #expect(panel.list.items.filter { $0.role == .heading }.map(\.title) == ["Branches", "Worktrees"])
        #expect(panel.list.items.filter { $0.trailingSymbol == "checkmark" }.map(\.id) == [.option("a")])
        let heading = try #require(panel.list.row(for: .heading("a")))
        #expect(!heading.accessibilityPerformPress())
        let row = try #require(panel.list.row(for: .option("c")))
        #expect(row.accessibilityPerformPress())
        #expect(selections == ["c"])
        box.update(options, selected: "gone")
        #expect(box.selectedID == nil && box.title == "Branch")
        #expect(panel.list.items.allSatisfy { $0.trailingSymbol.isEmpty })
        box.choose("gone")
        box.isEnabled = false
        box.choose("a")
        #expect(selections == ["c"])
    }

    @Test func nativeSearchAndKeyboardDoNotCommitMarkedText() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search branches or worktrees…")
        panel.update(options, selected: "c")
        var selections = [String]()
        var dismissed = false
        panel.onSelect = { selections.append($0) }
        panel.onDismiss = { dismissed = true }
        let window = host(panel)
        defer { window.close() }
        let editor = try #require(panel.field.currentEditor() as? NSTextView)
        #expect(editor === window.firstResponder)
        #expect(panel.field.focusRingType == .none && !panel.field.isBordered && !panel.field.isBezeled)
        #expect(panel.list.selectedID == .option("c"))
        let frame = panel.field.frame
        let size = panel.intrinsicContentSize
        editor.insertText("default CAFE", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(panel.list.selectedID == .option("a"))
        #expect(panel.list.items.count == 2)
        panel.query = "work main"
        #expect(panel.list.selectedID == .option("c"))
        panel.query = "unknown"
        #expect(panel.list.isHidden && panel.list.items.isEmpty)
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(selections.isEmpty)
        panel.query = "main"
        window.layoutIfNeeded()
        #expect(panel.field.frame == frame && panel.intrinsicContentSize == size)
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(panel.list.selectedID == .option("c"))
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(selections == ["c"])
        editor.setMarkedText(
            "も", selectedRange: NSRange(location: 1, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(editor.hasMarkedText())
        for command in [
            #selector(NSResponder.cancelOperation(_:)), #selector(NSResponder.insertNewline(_:)),
            #selector(NSResponder.moveUp(_:)),
        ] {
            #expect(!panel.control(panel.field, textView: editor, doCommandBy: command))
        }
        #expect(!dismissed && selections == ["c"])
        editor.unmarkText()
        editor.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(dismissed)
        #expect(!window.isVisible)
    }

    @Test func searchScrollsToTheActiveRowAndKeepsTheHighlightAcrossRefresh() throws {
        _ = NSApplication.shared
        let panel = ComboPanel(placeholder: "Search models…")
        let choices = (0..<150).map { ComboOption("id\($0)", "Item \($0)", section: "Models") }
        panel.update(choices, selected: "id149")
        let size = panel.sizeFitting(NSSize(width: 225, height: 180))
        #expect(size.width <= 225 && size.height <= 180)
        let window = host(panel, size: size)
        defer { window.close() }
        let editor = try #require(panel.field.currentEditor() as? NSTextView)
        let last = try #require(panel.list.rect(for: .option("id149")))
        #expect(panel.list.documentVisibleRect.contains(last))
        #expect(panel.list.row(for: .option("id0")) == nil)
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(panel.list.selectedID == .option("id0"))
        #expect(panel.list.documentVisibleRect.minY == 0)
        panel.query = "item 1"
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(panel.list.selectedID == .option("id10"))
        panel.update(choices.reversed(), selected: "id11")
        #expect(panel.list.selectedID == .option("id10"))
        panel.reset()
        #expect(panel.query.isEmpty && panel.list.selectedID == .option("id11"))
    }
}
