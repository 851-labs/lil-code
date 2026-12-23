import AppKit
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor
struct MarkdownGuideTests {
    @Test func guidePairsSelectableSourcesWithRealTranscriptBlocks() throws {
        _ = NSApplication.shared
        let story = ComponentStory.markdown
        #expect(Catalog.path(story.id).map(\.title) == ["Foundations", "Markdown"])
        let match = story.matchingSection(for: "markdown nested list")
        #expect(story.variants[match] == "Nested lists")
        let stage = Stage()
        let board = NSPasteboard.withUniqueName()
        defer {
            stage.clear()
            board.releaseGlobally()
        }
        stage.place(0, 0, 940, 720)
        stage.mount(story, section: 0)
        try #require(stage.sections.count == MarkdownSample.all.count)
        for (i, section) in stage.sections.enumerated() {
            let reply = try #require(section.example.view as? MarkdownReply)
            let code = try #require(section.code)
            let raw = MarkdownSample.all[i].source
            #expect(section.preview.style == .card && !reply.pieces.isEmpty)
            #expect(code.example.language == .markdown && code.example.text.string == raw)
            #expect(code.copyButton.accessibilityLabel() == "Copy Markdown")
            #expect(code.expanded && !code.example.isCollapsible)
            #expect(code.subviews.compactMap { $0 as? NSButton } == [code.copyButton])
            #expect(code.example.text.superview?.subviews.count == 1)
            #expect(code.example.text.superview?.layer?.mask == nil)
            #expect(code.example.text.isAccessibilityElement() && !code.example.text.isHidden)
            code.copy(to: board)
            #expect(board.string(forType: .string) == raw)
            #expect(code.example.text.isSelectable && !code.example.text.isEditable)
            for width: CGFloat in [320, 640, 820] {
                _ = section.arrange(width: width, available: 680)
                #expect(section.preview.bounds.contains(reply.frame))
                #expect(reply.frame.maxY < code.frame.minY)
                #expect(reply.frame.width == width - (width < 580 ? 32 : 48))
                for piece in reply.pieces { #expect(reply.bounds.contains(piece.frame)) }
                let content = code.example.text.convert(code.example.text.bounds, to: code)
                #expect(code.bounds.contains(content) && code.bounds.maxY - content.maxY == 14)
                #expect(content.height == code.example.height(for: content.width))
            }
        }
    }

    @Test func replyFormattingCoversBlockAndInlineStyles() throws {
        _ = NSApplication.shared
        let story = ComponentStory.markdown
        func rendered(_ title: String) throws -> NSAttributedString {
            let index = try #require(story.variants.firstIndex(of: title))
            let reply = try #require(story.make(index).view as? MarkdownReply)
            let reading = try #require(reply.pieces.first as? Reading)
            return reading.attributedString()
        }
        let headings = try rendered("Headings")
        let lines = headings.string.split(separator: "\n")
        try #require(lines.count == 6)
        let offsets: [CGFloat] = [6, 3, 2, 1, 0, 0]
        for (i, title) in lines.enumerated() {
            let start = (headings.string as NSString).range(of: String(title)).location
            let font = try #require(headings.attribute(.font, at: start, effectiveRange: nil) as? NSFont)
            let size = NSFont.preferredFont(forTextStyle: .body).pointSize + offsets[i]
            #expect(font == NSFont.systemFont(ofSize: size, weight: i == 5 ? .medium : .semibold))
            let style = try #require(
                headings.attribute(.paragraphStyle, at: start, effectiveRange: nil) as? NSParagraphStyle)
            #expect(style.headerLevel == i + 1 && style.maximumLineHeight == 0)
        }
        for title in ["Paragraphs and line breaks", "Bullet list", "Numbered list", "Task list", "Block quotes"] {
            let prose = try rendered(title)
            let font = try #require(prose.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
            #expect(font == NSFont.preferredFont(forTextStyle: .body))
        }
        let paragraph = try rendered("Paragraphs and line breaks")
        #expect(paragraph.string.contains("lines join within"))
        #expect(paragraph.string.contains("footbridge\njust"))
        let continuation = try #require(
            paragraph.attribute(.paragraphStyle, at: paragraph.length - 1, effectiveRange: nil)
                as? NSParagraphStyle)
        #expect(continuation.paragraphSpacingBefore == continuation.lineSpacing)
        let text = try rendered("Inline styles")
        func attr(_ name: NSAttributedString.Key, at token: String) throws -> Any? {
            let range = (text.string as NSString).range(of: token)
            try #require(range.location != NSNotFound)
            return text.attribute(name, at: range.location, effectiveRange: nil)
        }
        let both = try #require(try attr(.font, at: "both") as? NSFont)
        #expect(both.fontDescriptor.symbolicTraits.contains([.bold, .italic]))
        #expect(try attr(.strikethroughStyle, at: "East") != nil)
        #expect(try attr(Reading.chip, at: "river.path") as? Bool == true)
        #expect(try rendered("Bullet list").string.hasPrefix("•\t"))
        #expect(try rendered("Numbered list").string.hasPrefix("3.\t"))
        #expect(try rendered("Task list").string.contains("☐\t"))
        let tables = try rendered("Tables")
        let reader = Reading(markdown: true)
        reader.display(tables)
        reader.setSelectedRange(NSRange(location: 0, length: tables.length))
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        #expect(reader.writeSelection(to: board, types: reader.writablePasteboardTypes))
        #expect(board.string(forType: .string)?.contains("Bridge\t07:10\t1.4") == true)
        let rule = try rendered("Thematic break")
        let marker = (rule.string as NSString).range(of: "---")
        try #require(marker.location != NSNotFound)
        #expect(rule.attribute(Reading.rule, at: marker.location, effectiveRange: nil) as? Bool == true)
        #expect(try rendered("Images and alternative text").string == "A heron in the reeds")
        #expect(try rendered("Escapes and literal HTML").string.contains("<em>Plain text</em>"))
        for (title, token) in [("Nested lists", "Rye bread"), ("Block quotes", "Even")] {
            let rich = try rendered(title)
            let location = (rich.string as NSString).range(of: token).location
            try #require(location != NSNotFound)
            let style = try #require(
                rich.attribute(.paragraphStyle, at: location, effectiveRange: nil) as? NSParagraphStyle)
            #expect(style.headIndent >= 28)
        }
    }

    @Test func renderedLinksActivateAndCodeWrappingIsIndependent() throws {
        let (window, gallery) = galleryWindow(size: CGSize(width: 1050, height: 780), story: .markdown)
        defer {
            gallery.stage.clear()
            window.close()
        }
        window.layoutIfNeeded()
        func section(_ title: String) throws -> GuideSection {
            try #require(gallery.stage.sections.first { $0.heading.stringValue == title })
        }
        func panel(_ section: GuideSection) throws -> BlockRow {
            let reply = try #require(section.example.view as? MarkdownReply)
            return try #require(reply.pieces.first as? BlockRow)
        }
        let links = try section("Links and attachments")
        let reply = try #require(links.example.view as? MarkdownReply)
        let prose = try #require(reply.pieces.first as? Reading)
        #expect(links.resetButton == nil)
        var activated = [String]()
        reply.open = { value, sender in
            #expect(sender === prose)
            activated.append(value)
        }
        let text = try #require(prose.textStorage)
        for label in ["Route guide", "Notes.md", "Trail map"] {
            let i = (text.string as NSString).range(of: label).location
            try #require(i != NSNotFound)
            let link = try #require(text.attribute(.link, at: i, effectiveRange: nil))
            prose.clicked(onLink: link, at: i)
        }
        #expect(activated == ["https://example.org", "document:notes", "asset:map"])
        let fenced = try section("Fenced code")
        let indented = try section("Indented code")
        let code = try panel(fenced)
        let plain = try panel(indented)
        #expect(!code.wrapped && !plain.wrapped)
        code.toggleWrap()
        plain.toggleWrap()
        #expect(code.wrapped && plain.wrapped)
        #expect(fenced.resetButton == nil && indented.resetButton == nil)
        #expect(gallery.stage.resetTarget == nil)
        code.toggleWrap()
        #expect(try panel(fenced) === code && !code.wrapped)
        #expect(code.body.isSelectable && !code.body.isEditable)
        #expect(try panel(indented) === plain && plain.wrapped)
    }
}
