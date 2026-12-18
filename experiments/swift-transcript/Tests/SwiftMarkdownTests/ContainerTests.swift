import Foundation
import SwiftMarkdown
import Testing

@Test func lazyLineRequiresAnOpenParagraph() {
    let doc = MarkdownParser.parse("> ~~~swift\n> print(1)\nnext\n\n- -\nend")
    #expect(doc.text == "print(1)\nnext\n\n\nend")
    #expect(doc.blocks.map(\.quoteDepth) == [1, 0, 0, 0, 0])
    #expect(doc.blocks.map(\.listDepth) == [0, 0, 1, 2, 0])
    let quoted = MarkdownParser.parse("> > \t  code")
    #expect(quoted.blocks.first?.kind == .code(language: nil, info: ""))
    #expect(quoted.text == "  code")
}

@Test func explicitLabelsAndAutolinkBoundaries() {
    let doc = MarkdownParser.parse("[https://site.net/東京](/a) [see www.site.net](/b)")
    #expect(doc.text == "https://site.net/東京 see www.site.net")
    #expect(doc.inlines.map(\.kind) == [
        .link(destination: "/a"), .link(destination: "/b"),
        .link(destination: "http://www.site.net"),
    ])
    #expect(doc.inlines.last?.range == NSRange(location: 24, length: 12))
    #expect(MarkdownParser.parse("www.site.net\0").inlines.isEmpty)
    #expect(MarkdownParser.parse("**label**www.site.net").inlines.map(\.kind) == [.strong])
}

@Test func longPunctuationAndUnicodeStayInBounds() {
    for unit in ["*_", "~~", "[]", "[a](", "abc.", "a_"] {
        let source = "🧭 " + String(repeating: unit, count: 2048) + "@ 東京"
        let doc = MarkdownParser.parse(source)
        #expect(doc.blocks.last.map { NSMaxRange($0.range) } == doc.text.utf16.count)
        #expect(doc.inlines.allSatisfy { NSMaxRange($0.range) <= doc.text.utf16.count })
    }
}

@Test func interruptedContainerConsumesShortBareFence() {
    // An interrupted container and a normally closed code block follow
    // different rules in the pinned MD4C configuration.
    let outside = MarkdownParser.parse("> ````\n> code\n`\nnext")
    #expect(outside.text == "code\nnext")
    #expect(outside.blocks.map(\.quoteDepth) == [1, 0])
    let inside = MarkdownParser.parse("> ````\n> code\n> `\n> next")
    #expect(inside.text == "code\n`\nnext")
    #expect(inside.blocks.map(\.quoteDepth) == [1])
}
