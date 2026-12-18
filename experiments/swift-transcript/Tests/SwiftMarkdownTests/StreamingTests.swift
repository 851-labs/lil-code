import Foundation
import SwiftMarkdown
import Testing

@Test func pendingContainerPrefixes() {
    let unquoted = MarkdownParser.parse("> a\n-")
    #expect(unquoted.text == "a\n")
    #expect(unquoted.blocks.map(\.quoteDepth) == [1, 0])
    #expect(unquoted.blocks.last?.listMarker == "•")
    let continuation = MarkdownParser.parse("> a\nb\n===")
    #expect(continuation.text == "a b ===")
    #expect(continuation.blocks.first?.kind == .paragraph)
    #expect(MarkdownParser.parse("-\t\tcode").text == "  code")
}

@Test func literalControlsInCode() {
    // MarkdownBlocks emits a replacement followed by the original NUL in block code.
    let doc = MarkdownParser.parse("`a\0b`\n\n~~~swift\t \nx\0\0y\n~~~")
    #expect(doc.text == "a\0b\nx�\0�\0y")
    #expect(doc.blocks.last?.kind == .code(language: "swift", info: "swift\t"))
    #expect(doc.blocks.last?.range == NSRange(location: 4, length: 6))
}

@Test func malformedDelimitersAdjacentToLinks() {
    #expect(MarkdownParser.parse("~~https://example.net").inlines.isEmpty)
    let strong = MarkdownParser.parse("**https://example.net**")
    #expect(strong.inlines.map(\.kind) == [.strong, .link(destination: "https://example.net")])
}

@Test func repeatedMalformedLinks() {
    let source = String(repeating: "name_", count: 8_192) + "missing@ " + String(repeating: "[a](", count: 4_096)
    let doc = MarkdownParser.parse(source)
    #expect(doc.text == source)
    #expect(doc.inlines.isEmpty)
}

@Test func consecutiveFencesPreserveOnlyInternalNewlines() {
    for separator in ["\n", "\r\n", "\r"] {
        let source = ["intro", "~~~", "one", "", "~~~", "~~~", "~~~", "~~~", "🐯", "end"].joined(separator: separator)
        let doc = MarkdownParser.parse(source)
        #expect(doc.text == "intro\none\n\n\n🐯\nend")
        #expect(doc.blocks.last?.range == NSRange(location: 12, length: 6))
    }
}
