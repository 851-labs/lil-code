import AppKit
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor
struct TypographyTests {
    @Test func tablesRenderMeasuredFontsAndCopySwiftAtEveryWidth() throws {
        let (window, gallery) = galleryWindow(size: CGSize(width: 1120, height: 820), story: .typography)
        defer {
            gallery.stage.clear()
            window.close()
        }
        window.layoutIfNeeded()
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        let sections = gallery.stage.sections
        #expect(sections.map { $0.heading.stringValue } == ["System text styles", "Lil Code"])
        #expect(sections.allSatisfy { $0.resetButton == nil })
        let system = try #require(sections[0].example.view as? TypeTable)
        let client = try #require(sections[1].example.view as? TypeTable)
        let styles: [NSFont.TextStyle] = [
            .largeTitle, .title1, .title2, .title3, .headline, .subheadline, .body, .callout, .footnote, .caption1,
            .caption2,
        ]
        #expect(system.rows.map(\.font) == styles.map { NSFont.preferredFont(forTextStyle: $0) })
        for level in 1...6 {
            let row = try #require(client.rows.first { $0.name == "Heading \(level)" })
            #expect(row.font == ReplyFont.heading(level))
        }
        #expect(client.rows.first { $0.name == "Body and lists" }?.font == ReplyFont.body)
        #expect(client.rows.first { $0.name == "Form footer" }?.size == "11.5")
        #expect(
            client.rows.first { $0.name == "Code" }?.swift
                == "NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)")
        #expect(
            client.rows.first { $0.name == "Code header" }?.swift
                == "NSFont.systemFont(ofSize: 13, weight: .medium)")
        #expect(
            client.rows.first { $0.name == "Body and lists" }?.swift
                == "NSFont.preferredFont(forTextStyle: .body)")
        for view in [system, client] {
            let table = view.table
            #expect(table.numberOfRows == view.rows.count)
            for width: CGFloat in [760, 300, 719, 720, 760] {
                view.setFrameSize(CGSize(width: width, height: view.height))
                view.layoutSubtreeIfNeeded()
                #expect(table.tableColumns[1].isHidden == (width < 720))
                #expect(table.tableColumns.filter { !$0.isHidden }.reduce(0) { $0 + $1.width } == width)
                for (i, row) in view.rows.enumerated() {
                    view.copy(i, to: board)
                    #expect(board.string(forType: .string) == row.swift)
                    let values = [row.name, row.token, row.size + " pt", row.weight]
                    for (index, column) in table.tableColumns.enumerated() where !column.isHidden {
                        let cell = try #require(
                            table.view(atColumn: index, row: i, makeIfNecessary: true) as? NSTableCellView)
                        let text = try #require(cell.textField)
                        #expect(text.stringValue == values[index])
                        if index == 0 { #expect(text.font == row.font) }
                        if index == 1 { #expect(text.fittingSize.width + 12 <= text.frame.width) }
                        #expect(
                            text.fittingSize.width <= text.frame.width, "\(row.name) / \(column.title) at \(width)"
                        )
                        #expect(abs(text.frame.midY - cell.bounds.midY) < 1)
                    }
                }
            }
        }
    }
}
