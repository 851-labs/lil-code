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
        for i in story.variants.indices {
            let example = story.make(i)
            let view = try #require(example.view as? MarkdownComparison)
            #expect(view.markup.string == MarkdownSample.all[i].source)
            #expect(view.markup.isSelectable && !view.markup.isEditable)
            #expect(!view.reply.pieces.isEmpty)
            for width: CGFloat in [760, 320, 640] {
                let height = example.height(width: width, available: 680)
                let box = CGRect(x: 0, y: 0, width: width, height: height)
                #expect(box.contains(view.markup.frame) && box.contains(view.reply.frame))
                #expect(!view.markup.frame.intersects(view.reply.frame))
                if width < 640 {
                    #expect(view.markup.frame.maxY < view.reply.frame.minY)
                } else {
                    #expect(view.markup.frame.maxX < view.reply.frame.minX)
                }
                for piece in view.reply.pieces { #expect(view.reply.bounds.contains(piece.frame)) }
            }
        }
    }

    @Test func replyFormattingCoversBlockAndInlineStyles() throws {
        _ = NSApplication.shared
        let story = ComponentStory.markdown
        func rendered(_ title: String) throws -> NSAttributedString {
            let index = try #require(story.variants.firstIndex(of: title))
            let pair = try #require(story.make(index).view as? MarkdownComparison)
            let reading = try #require(pair.reply.pieces.first as? Reading)
            return reading.attributedString()
        }
        let headings = try rendered("Headings")
        let lines = headings.string.split(separator: "\n")
        try #require(lines.count == 6)
        let levels: [NSFont.TextStyle] = [.largeTitle, .title1, .title2, .title3, .headline, .callout]
        for (i, title) in lines.enumerated() {
            let start = (headings.string as NSString).range(of: String(title)).location
            let font = try #require(headings.attribute(.font, at: start, effectiveRange: nil) as? NSFont)
            #expect(font.pointSize == NSFont.preferredFont(forTextStyle: levels[i]).pointSize)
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
        #expect(try rendered("Tables").string.contains("Bridge\t07:10\t1.4"))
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
            let pair = try #require(section.example.view as? MarkdownComparison)
            return try #require(pair.reply.pieces.first as? BlockRow)
        }
        let links = try section("Links and attachments")
        let pair = try #require(links.example.view as? MarkdownComparison)
        let prose = try #require(pair.reply.pieces.first as? Reading)
        #expect(links.resetButton == nil)
        var activated = [String]()
        pair.reply.open = { value, sender in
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
