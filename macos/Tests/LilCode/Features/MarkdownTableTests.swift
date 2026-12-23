import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct MarkdownTableTests {
    private func rect(_ token: String, in view: Reading) throws -> NSRect {
        let layout = try #require(view.layoutManager)
        let container = try #require(view.textContainer)
        let range = (view.string as NSString).range(of: token)
        try #require(range.location != NSNotFound)
        let glyphs = layout.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
        return layout.boundingRect(forGlyphRange: glyphs, in: container)
    }

    @Test func mixedWidthsStayInTheirColumnAcrossResizesAndSeparateTables() throws {
        _ = NSApplication.shared
        let reply = MarkdownReply()
        let source = """
            ### Features

            | Feature | Description |
            | :--- | :--- |
            | 📝 Multiple-choice quizzes | Test your knowledge |
            | 🔥 Streaks | Study daily |
            | ⭐ XP | Earn points |

            ### Lessons

            | ID | Section | Count |
            | --- | --- | ---: |
            | 1 | Changing, Replacing & Renewing | 12 |
            | 2 | Driving | 3 |

            After both tables
            """
        reply.show(source, assets: .init(), wraps: [])
        let text = try #require(reply.pieces.first as? Reading)
        #expect(reply.pieces.count == 1)
        for width: CGFloat in [736, 310, 736] {
            let height = reply.arrange(width: width)
            let description = try rect("Description", in: text)
            let long = try rect("Multiple-choice quizzes", in: text)
            #expect(long.maxX < description.minX)
            #expect((long.height > description.height + 2) == (width == 310))
            for token in ["Test", "Study", "Earn"] {
                #expect(try rect(token, in: text).minX == description.minX)
            }
            #expect(try rect("Streaks", in: text).minY >= long.maxY)
            let section = try rect("Section", in: text)
            #expect(section.minX < description.minX)
            #expect(try rect("Changing", in: text).minX == section.minX)
            #expect(try rect("Driving", in: text).minX == section.minX)
            let count = try rect("Count", in: text)
            for token in ["12", "3"] {
                #expect(abs(try rect(token, in: text).maxX - count.maxX) < 1)
            }
            let after = try rect("After both", in: text)
            #expect(after.minX == 0 && after.maxY <= height)
        }
    }

    @Test func widerStreamedCellsKeepSelectionStylesAndClipboardColumns() throws {
        _ = NSApplication.shared
        let reply = MarkdownReply()
        let start = """
            Item | Guide | Notes
            :--- | :---: | ---
            One | [Map](https://example.org) | **Hill**
            """
        reply.show(start, assets: .init(), wraps: [], streaming: true)
        _ = reply.arrange(width: 736)
        let view = try #require(reply.pieces.first as? Reading)
        let selected = (view.string as NSString).range(of: "Map")
        let first = try rect("Guide", in: view)
        view.setSelectedRange(selected)
        let end = start + "\n🧭 Much longer place name | | `path`\nEast | Next | "
        reply.show(end, assets: .init(), wraps: [], streaming: true)
        _ = reply.arrange(width: 736)
        #expect(reply.pieces.first === view)
        #expect(view.selectedRange() == selected)
        let guide = try rect("Guide", in: view)
        #expect(guide.minX > first.minX)
        #expect(abs(try rect("Map", in: view).midX - guide.midX) < 1)
        let notes = try rect("Notes", in: view)
        #expect(try rect("path", in: view).minX == notes.minX)
        let storage = try #require(view.textStorage)
        #expect(
            storage.attribute(.link, at: selected.location, effectiveRange: nil) as? String
                == "https://example.org")
        let path = (view.string as NSString).range(of: "path")
        #expect(storage.attribute(Reading.chip, at: path.location, effectiveRange: nil) as? Bool == true)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        view.setSelectedRange(NSRange(location: selected.location, length: NSMaxRange(path) - selected.location))
        #expect(view.writeSelection(to: board, types: view.writablePasteboardTypes))
        #expect(board.string(forType: .string) == "Map\tHill\n🧭 Much longer place name\t\tpath")
        #expect(board.data(forType: .rtf) != nil)
    }
}
