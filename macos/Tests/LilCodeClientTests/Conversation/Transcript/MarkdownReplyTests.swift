import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct MarkdownReplyTests {
    @Test func nativeSelectionCentersEachLineWithoutRaisingCopiedText() throws {
        _ = NSApplication.shared
        let reply = MarkdownReply()
        let source = """
            # Morning walk

            A few steps into the garden we spotted a bright blue bird on a branch beside the path.

            - A [guide](https://example.org) for the trail

            Place | Details
            --- | ---
            Bridge | Water flowing below

            Last line
            """
        reply.show(source, assets: .init(), wraps: [])
        let view = try #require(reply.pieces.first as? Reading)
        let layout = try #require(view.layoutManager)
        let container = try #require(view.textContainer)
        let storage = try #require(view.textStorage)
        let range = NSRange(location: 0, length: storage.length)
        view.setSelectedRange(range)
        for width: CGFloat in [736, 215, 736] {
            let height = reply.arrange(width: width)
            #expect(view.selectedRange() == range)
            let selection = layout.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
            var lines = 0
            layout.enumerateLineFragments(forGlyphRange: selection) { line, _, _, glyphs, _ in
                let index = layout.characterIndexForGlyph(at: glyphs.location)
                let font = storage.attribute(.font, at: index, effectiveRange: nil) as! NSFont
                let baseline = line.minY + layout.location(forGlyphAt: glyphs.location).y
                let first = NSRange(location: glyphs.location, length: 1)
                layout.enumerateEnclosingRects(
                    forGlyphRange: first, withinSelectedGlyphRange: first, in: container
                ) {
                    rect, _ in
                    #expect(rect.midY >= baseline - font.capHeight / 2)
                    #expect(rect.midY <= baseline - font.xHeight / 2)
                    #expect(rect.minY >= 0 && rect.maxY <= height)
                    lines += 1
                }
            }
            #expect(lines >= 8)
        }
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        #expect(view.writeSelection(to: board, types: view.writablePasteboardTypes))
        let data = try #require(board.data(forType: .rtf))
        let pasted = try #require(NSAttributedString(rtf: data, documentAttributes: nil))
        let word = (pasted.string as NSString).range(of: "garden")
        try #require(word.location != NSNotFound)
        let raised = pasted.attribute(.baselineOffset, at: word.location, effectiveRange: nil) as? NSNumber
        #expect((raised?.doubleValue ?? 0) == 0)
    }

    @Test func wrappedLinesHardBreaksAndListItemsShareOneBaselineInterval() throws {
        _ = NSApplication.shared
        let view = MarkdownReply()
        let source = """
            A sentence that wraps across several lines in a narrow column so we can measure the first two.

            At the river\\
            On the bridge

            - Alder
            - Willow
            """
        view.show(source, assets: .init(), wraps: [])
        _ = view.arrange(width: 215)
        let text = try #require(view.pieces.first as? Reading)
        let layout = try #require(text.layoutManager)
        var baselines = [CGFloat]()
        layout.enumerateLineFragments(forGlyphRange: NSRange(location: 0, length: layout.numberOfGlyphs)) {
            line, _, _, span, _ in
            baselines.append(line.minY + layout.location(forGlyphAt: span.location).y)
        }
        let n = baselines.count
        try #require(n >= 6)
        let interval = baselines[1] - baselines[0]
        let body = ReplyFont.body
        #expect(abs(interval - (body.ascender - body.descender + body.leading + 7)) < 1)
        #expect(abs(baselines[n - 3] - baselines[n - 4] - interval) < 1)
        #expect(abs(baselines[n - 1] - baselines[n - 2] - interval) < 1)
        #expect(baselines[n - 2] - baselines[n - 3] > interval + 10)
    }

    @Test func stylesAndLinkTargetsStayInsideTheirRanges() throws {
        _ = NSApplication.shared
        let view = MarkdownReply()
        var assets = TranscriptAssets()
        var reads = 0
        assets.images["sample"] = {
            reads += 1
            return nil
        }
        let text = """
            ### 1. [The ridge](https://example.com/ridge) ⭐ **Our pick**

            - One
            - Two

            On `main`, see [a photograph](asset:sample) and [missing](asset:other). [Unsafe](file:///sample)
            """
        view.show(text, assets: assets, wraps: [])
        let prose = try #require(view.pieces.first as? Reading)
        let storage = try #require(prose.textStorage)
        let rendered = storage.string as NSString
        func attribute(_ key: NSAttributedString.Key, _ substring: String) throws -> Any? {
            let range = rendered.range(of: substring)
            try #require(range.location != NSNotFound)
            return storage.attribute(key, at: range.location, effectiveRange: nil)
        }
        #expect(view.pieces.count == 1)
        #expect(storage.string.hasPrefix("1. The ridge ⭐ Our pick"))
        #expect(storage.string.contains("•\tOne\n•\tTwo"))
        #expect(try attribute(.link, "The ridge") as? String == "https://example.com/ridge")
        #expect(try attribute(.link, "a photograph") as? String == "asset:sample")
        for value in ["1.", "⭐", "Our pick", "missing", "Unsafe"] {
            #expect(try attribute(.link, value) == nil)
        }
        #expect(try attribute(Reading.chip, "main") as? Bool == true)
        #expect(try attribute(.attachment, "\u{fffc}") != nil)
        #expect((try attribute(.paragraphStyle, "Two") as? NSParagraphStyle)?.headIndent == 28)
        #expect(reads == 0)
        #expect(view.arrange(width: 300) > view.arrange(width: 736))
        for value in [
            "javascript:alert(0)", "data:text/plain,hello", "https://name:pass@example.com", "file:///demo",
            "asset:unknown",
        ] {
            #expect(assets.destination(value) == nil)
        }
    }

    @Test func wrapsOnlyTheChosenPanelAndCopiesTheOriginal() throws {
        _ = NSApplication.shared
        let view = MarkdownReply()
        let diagram = "   ┌───────┐  \n\n   │ 🏔    │  \n   └───────┘\n" + String(repeating: "wide   ", count: 28)
        let source = "Above\n\n```\n\(diagram)\n```\n\nBelow\n\n```swift\nlet score = 1\n```"
        view.show(source, assets: .init(), wraps: [])
        try #require(view.pieces.count == 4)
        let panel = try #require(view.pieces[1] as? BlockRow)
        let swift = try #require(view.pieces[3] as? BlockRow)
        #expect(panel.body.string == diagram)
        #expect((view.pieces[2] as? Reading)?.string == "Below")
        let first = view.arrange(width: 330)
        #expect(panel.body.frame.width > panel.codeScroll.frame.width)
        view.show(source, assets: .init(), wraps: [1])
        #expect(view.arrange(width: 330) > first)
        #expect(panel.wrapped && !swift.wrapped)
        #expect(panel.body.frame.width == panel.codeScroll.frame.width)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        panel.copy.copyText(panel.body.string, name: "Copy code", to: board)
        #expect(board.string(forType: .string)?.utf8.elementsEqual(diagram.utf8) == true)
    }

    @Test func partialFencesKeepProseAndCodeSelection() throws {
        _ = NSApplication.shared
        let view = MarkdownReply()
        let first = "**Output**\n\n```swift\nlet value = 3"
        view.show(first, assets: .init(), wraps: [])
        let prose = try #require(view.pieces.first as? Reading)
        let panel = try #require(view.pieces.last as? BlockRow)
        panel.body.setSelectedRange(NSRange(location: 4, length: 5))
        prose.setSelectedRange(NSRange(location: 1, length: 3))
        view.show(first + "7\n```\n\nFinished", assets: .init(), wraps: [])
        #expect(view.pieces.first === prose)
        #expect(panel.body.string == "let value = 37")
        #expect(panel.body.selectedRange() == NSRange(location: 4, length: 5))
        #expect(prose.selectedRange() == NSRange(location: 1, length: 3))
        #expect(
            panel.body.textStorage?.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor
                == .systemPink)
    }
}
