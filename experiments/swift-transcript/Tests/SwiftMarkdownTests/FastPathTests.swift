import Foundation
import SwiftMarkdown
import Testing

@Test func proseAndSoftBreaks() {
    let first = "The first paragraph contains two sentences."
    let next = "Every sample contains a full snapshot."
    let last = "Rain arrived in London."
    let doc = MarkdownParser.parse(first + "\n" + next + "\n\n\n" + last + "\n\n")
    #expect(doc.text == first + " " + next + "\n" + last)
    let length = first.count + next.count + 1
    #expect(doc.blocks.map(\.range) == [
        NSRange(location: 0, length: length), NSRange(location: length + 1, length: last.count),
    ])
    for suffix in ["https://example.net", "www.example.net", "ftp://example.net", "name@example.net"] {
        let linked = MarkdownParser.parse(first + "\n" + next + "\n" + suffix)
        #expect(linked.inlines.count == 1)
    }
    let decorated = MarkdownParser.parse(first + "\n" + next + "\n\n> **🌡**")
    #expect(decorated.blocks.last?.quoteDepth == 1)
    #expect(decorated.inlines.first?.range == NSRange(location: length + 1, length: 2))
}

@Test func reuseInlineStorageAcrossDifferentScopes() {
    let doc = MarkdownParser.parse("**Title**\n\n*italic* and [link](x)\n\n| 🌡 | a |\n|--|--|\n|[unfinished| `b` |\n\n> ~~old~~")
    #expect(doc.inlines.map(\.kind) == [.strong, .emphasis, .link(destination: "x"), .code, .strikethrough])
    #expect(doc.inlines.map { (doc.text as NSString).substring(with: $0.range) } == [
        "Title", "italic", "link", "b", "old",
    ])
}
