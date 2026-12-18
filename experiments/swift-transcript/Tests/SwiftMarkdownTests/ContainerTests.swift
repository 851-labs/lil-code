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

@Test func taskTextDoesNotRestartBlockRecognition() {
    for text in ["## Heading", "- item", "- [x] task", "> quote", "---", "~~~swift", "```js", ""] {
        let doc = MarkdownParser.parse("- [ ] " + text + "\nnext")
        #expect(doc.text == text + " next")
        #expect(doc.blocks.map(\.kind) == [.paragraph])
        #expect(doc.blocks.first?.taskChecked == false)
    }
    let empty = MarkdownParser.parse("1) [X]\n   ===")
    #expect(empty.blocks.map(\.kind) == [.heading(level: 1)])
    #expect(empty.blocks.first?.taskChecked == true)
    let lazy = MarkdownParser.parse("> - [ ] **label**\n   ===")
    #expect(lazy.text == "label ===")
    #expect(lazy.inlines.map(\.kind) == [.strong])
}

@Test func nestedContainersRespectOuterBoundaries() {
    let fenced = MarkdownParser.parse("> - ~~~swift\n~~~")
    #expect(fenced.blocks.map(\.kind) == [.code(language: "swift", info: "swift")])
    #expect(fenced.blocks.first?.quoteDepth == 1)
    #expect(fenced.blocks.first?.listDepth == 1)
    let indented = MarkdownParser.parse("- >     let n = 1\nnext")
    #expect(indented.blocks.map(\.listDepth) == [1, 0])
    #expect(indented.blocks.map(\.quoteDepth) == [1, 0])
}

@Test func angleAutolinksRemainInExplicitLabels() {
    let doc = MarkdownParser.parse("[<https://site.org>][ref]\n\n[ref]: /page")
    #expect(doc.text == "https://site.org")
    #expect(doc.inlines.map(\.kind) == [.link(destination: "/page"), .link(destination: "https://site.org")])
    #expect(doc.inlines.map(\.range) == Array(repeating: NSRange(location: 0, length: 16), count: 2))
}
