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
        #expect(headings.string.split(separator: "\n").count == 6)
        let paragraph = try rendered("Paragraphs and line breaks")
        #expect(paragraph.string.contains("lines join within"))
        #expect(paragraph.string.contains("footbridge\njust"))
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
        #expect(try rendered("Thematic break").string.contains("──"))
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

    @Test func sampleLinksStayInTheGuideAndCodeWrappingIsIndependent() throws {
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
        prose.onLink("document:notes")
        #expect(links.feedback.stringValue == "Notes.md")
        prose.onLink("asset:map")
        #expect(links.feedback.stringValue == "Trail map")
        prose.onLink("https://example.org/river")
        #expect(links.feedback.stringValue == "https://example.org/river")
        prose.onLink("file:///example")
        #expect(links.feedback.stringValue == "https://example.org/river")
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
