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

    @Test func labelsAndHorizontalRulesSpanTheReadingColumn() throws {
        _ = NSApplication.shared
        let reply = MarkdownReply()
        let source = """
            Trail | Time | Miles
            --- | :---: | ---:
            Bridge | 07:10 | 1.4
            Meadow | 08:20 | 3.2
            Mill | 09:00 | 4.5
            """
        reply.show(source, assets: .init(), wraps: [])
        let view = try #require(reply.pieces.first as? Reading)
        let storage = try #require(view.textStorage)
        func cell(_ word: String, _ font: NSFont) throws -> NSTextTableBlock {
            let start = (storage.string as NSString).range(of: word).location
            try #require(start != NSNotFound)
            let attrs = storage.attributes(at: start, effectiveRange: nil)
            #expect(attrs[.font] as? NSFont == font)
            let style = try #require(attrs[.paragraphStyle] as? NSParagraphStyle)
            return try #require(style.textBlocks.first as? NSTextTableBlock)
        }
        for width: CGFloat in [736, 493, 310, 736] {
            _ = reply.arrange(width: width)
            let header = try cell("Miles", ReplyFont.tableHeading)
            let label = try cell("Bridge", ReplyFont.tableHeading)
            let value = try cell("07:10", ReplyFont.body)
            let last = try cell("4.5", ReplyFont.body)
            #expect(header.table === label.table && value.table === last.table)
            #expect(header.borderColor(for: .maxY) == NSColor.separatorColor)
            #expect(value.borderColor(for: .maxY) != header.borderColor(for: .maxY))
            for block in [header, label, value, last] {
                #expect(block.width(for: .border, edge: .maxY) == (block === last ? 0 : 1))
                for edge: NSRectEdge in [.minY, .minX, .maxX] {
                    #expect(block.width(for: .border, edge: edge) == 0)
                }
            }
            #expect(try rect("Bridge", in: view).minX == 0)
            #expect(abs(try rect("4.5", in: view).maxX - width) < 1)
            let pitch = try rect("Meadow", in: view).minY - rect("Bridge", in: view).minY
            #expect(abs(pitch - 41) < 1)
        }
    }

    @Test func narrowTablesKeepLongLabelsReadableAndPreserveSelection() throws {
        _ = NSApplication.shared
        let reply = MarkdownReply()
        let source = """
            Feature | Location | Common sightings
            --- | --- | ---
            Observation deck | Beside the pond | Ducks feeding near the edge of the water
            Footbridge | [West path](https://example.org) | Herons in the shallows
            """
        reply.show(source, assets: .init(), wraps: [], streaming: true)
        _ = reply.arrange(width: 736)
        let view = try #require(reply.pieces.first as? Reading)
        let selected = (view.string as NSString).range(of: "West path")
        view.setSelectedRange(selected)
        for width: CGFloat in [310, 380, 736] {
            _ = reply.arrange(width: width)
            #expect(reply.pieces.first === view)
            #expect(view.selectedRange() == selected)
            #expect(view.textStorage?.attribute(.link, at: selected.location, effectiveRange: nil) != nil)
            let word = try rect("Observation", in: view)
            #expect(word.height <= ReplyFont.body.pointSize * 2)
            #expect(word.maxX < (try rect("Location", in: view)).minX)
            let sentence = try rect("Ducks feeding near the edge of the water", in: view)
            #expect((sentence.height > word.height + 2) == (width != 736))
            #expect(try rect("Footbridge", in: view).minY > sentence.maxY)
        }
    }

    @Test func singlePointResizesDoNotSwitchColumnLayouts() throws {
        _ = NSApplication.shared
        let reply = MarkdownReply()
        reply.show(
            """
            Landmark | Location | Things to see
            --- | --- | ---
            Observatory | South side of the hill | Look through a telescope at the mountains
            Boardwalk | Between the two bridges | Waterfowl and songbirds among the reeds
            """, assets: .init(), wraps: [])
        let view = try #require(reply.pieces.first as? Reading)
        var previous: (middle: CGFloat, trailing: CGFloat, height: CGFloat)?
        for width in 280...736 {
            let height = reply.arrange(width: CGFloat(width))
            let middle = try rect("Location", in: view).minX
            let trailing = try rect("Things", in: view).minX
            if let previous {
                #expect((0...1).contains(middle - previous.middle))
                #expect((0...1).contains(trailing - previous.trailing))
                #expect(height <= previous.height)
            }
            previous = (middle, trailing, height)
        }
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
        for width: CGFloat in [736, 310, 280, 310, 736] {
            let height = reply.arrange(width: width)
            let description = try rect("Description", in: text)
            let long = try rect("Multiple-choice quizzes", in: text)
            #expect(long.maxX < description.minX)
            if width == 280 {
                #expect(long.height > description.height + 2)
            } else if width == 736 {
                #expect(long.height == description.height)
            }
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
