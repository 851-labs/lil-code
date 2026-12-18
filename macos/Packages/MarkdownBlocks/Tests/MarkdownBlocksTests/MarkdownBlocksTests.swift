import Foundation
import MarkdownBlocks
import Testing

extension MarkdownDocument {
    fileprivate func substring(_ range: NSRange) -> String {
        (text as NSString).substring(with: range)
    }

    fileprivate var lines: [String] { blocks.map { substring($0.range) } }
}

@Test func mixedReply() {
    let doc = MarkdownParser.parse(
        """
        ## Changes

        First **bold** and *italic*, ~~old~~ and `new`.
        Next line\\
        Hard break.

        ---

        > A quote
        >
        > > Nested
        """)
    #expect(
        doc.lines == [
            "Changes", "First bold and italic, old and new. Next line\nHard break.", "", "A quote", "Nested",
        ])
    #expect(doc.blocks.map(\.kind) == [.heading(level: 2), .paragraph, .thematicBreak, .paragraph, .paragraph])
    #expect(doc.blocks.map(\.quoteDepth) == [0, 0, 0, 1, 2])
    #expect(doc.inlines.map(\.kind) == [.strong, .emphasis, .strikethrough, .code])
    #expect(doc.inlines.map { doc.substring($0.range) } == ["bold", "italic", "old", "new"])
}

@Test func utf16RangesInRenderedText() {
    let doc = MarkdownParser.parse("👩🏾‍💻\n===\n\n🇳🇿 **e\u{301} *💡*** [文](https://example.com/?a=1&amp;b=2)")
    #expect(doc.text == "👩🏾‍💻\n🇳🇿 e\u{301} 💡 文")
    #expect(doc.blocks.map(\.range) == [NSRange(location: 0, length: 7), NSRange(location: 8, length: 12)])
    #expect(
        doc.inlines.map(\.range) == [
            NSRange(location: 13, length: 5), NSRange(location: 16, length: 2), NSRange(location: 19, length: 1),
        ])
    #expect(doc.inlines.map(\.kind) == [.strong, .emphasis, .link(destination: "https://example.com/?a=1&b=2")])
    #expect(doc.inlines.map { doc.substring($0.range) } == ["e\u{301} 💡", "💡", "文"])
}

@Test func nestedTightAndLooseLists() {
    let doc = MarkdownParser.parse(
        """
        > 3) **Start**
        >    - [x] ship 🚢
        >    - [ ] review
        > 4) finish

        - first

          second paragraph

        - third
        """)
    #expect(doc.lines == ["Start", "ship 🚢", "review", "finish", "first", "second paragraph", "third"])
    #expect(doc.blocks.map(\.listDepth) == [1, 2, 2, 1, 1, 1, 1])
    #expect(doc.blocks.map(\.quoteDepth) == [1, 1, 1, 1, 0, 0, 0])
    #expect(doc.blocks.map(\.listMarker) == ["3)", "•", "•", "4)", "•", nil, "•"])
    #expect(doc.blocks.map(\.taskChecked) == [nil, true, false, nil, nil, nil, nil])
}

@Test func tableCellsUseGlobalOffsets() throws {
    let doc = MarkdownParser.parse(
        """
        Intro 🐯

        | Kind | A | B | C |
        | --- | :--- | :---: | ---: |
        | x | **🐘** | | z |
        """)
    #expect(doc.lines == ["Intro 🐯", "Kind\tA\tB\tC", "x\t🐘\t\tz"])
    let body = try #require(doc.blocks.last)
    guard case .tableRow(header: false, let cells) = body.kind else {
        Issue.record("Expected a table body row")
        return
    }
    #expect(cells.map(\.alignment) == [.unspecified, .left, .center, .right])
    #expect(cells.map { doc.substring($0.range) } == ["x", "🐘", "", "z"])
    #expect(doc.inlines.first?.range == cells.dropFirst().first?.range)
    guard case .tableRow(header: true, let titles) = doc.blocks.dropFirst().first?.kind else {
        Issue.record("Expected a table header")
        return
    }
    #expect(titles.map { doc.substring($0.range) } == ["Kind", "A", "B", "C"])
}

@Test func codeMetadataAndWhitespace() {
    let doc = MarkdownParser.parse(
        """
        ```swift title="🐣"
        let a = "**bold**"
          run()

        ```
        ~~~python
        print(42)
        ~~~

            indented
        """)
    #expect(doc.lines == ["let a = \"**bold**\"\n  run()\n", "print(42)", "indented"])
    #expect(
        doc.blocks.map(\.kind) == [
            .code(language: "swift", info: "swift title=\"🐣\""),
            .code(language: "python", info: "python"),
            .code(language: nil, info: ""),
        ])
    #expect(doc.inlines.isEmpty)
}

@Test func reparseOnlyTheActiveReply() {
    var source = "Before\n\n```swift\n"
    let empty = MarkdownParser.parse(source)
    #expect(empty.lines == ["Before", ""])
    source += "let 🎲 = "
    let partial = MarkdownParser.parse(source)
    #expect(partial.lines == ["Before", "let 🎲 = "])
    source += "42\r\n```\n\n**Done"
    let interim = MarkdownParser.parse(source)
    #expect(interim.lines == ["Before", "let 🎲 = 42", "**Done"])
    source += "**"
    let finished = MarkdownParser.parse(source)
    #expect(finished.lines == ["Before", "let 🎲 = 42", "Done"])
    #expect(finished.inlines.first?.kind == .strong)
    #expect(partial.blocks.first == finished.blocks.first)
    #expect(partial.blocks.last?.kind == .code(language: "swift", info: "swift"))
}

@Test func literalHTMLImagesControlsAndEntities() {
    let doc = MarkdownParser.parse(
        "<b>raw</b> ![alt](https://example.org/a) &lt; &#x1F680; &amp; &unknown; a\u{0}b")
    #expect(doc.text == "<b>raw</b> alt < 🚀 & &unknown; a�b")
    #expect(doc.inlines.isEmpty)
    #expect(doc.blocks.first?.range.length == doc.text.utf16.count)
}

@Test func laterReferenceDefinitionsUpdateEarlierLinks() {
    let reply = "[**Read** ![*alt*](image)][id]"
    let pending = MarkdownParser.parse(reply)
    #expect(pending.inlines.map(\.kind) == [.strong, .emphasis])
    let resolved = MarkdownParser.parse(reply + "\n\n[id]: /help")
    #expect(resolved.text == "Read alt")
    #expect(resolved.inlines.map(\.kind) == [.link(destination: "/help"), .strong, .emphasis])
    #expect(resolved.inlines.map { resolved.substring($0.range) } == ["Read alt", "Read", "alt"])
}

@Test func oversizedReplyPreservesTheFullSource() {
    let source = "## title\n" + String(repeating: "🚀", count: 4 * 1024 * 1024)
    let doc = MarkdownParser.parse(source)
    #expect(doc.text == source)
    #expect(doc.blocks.map(\.kind) == [.paragraph])
    #expect(doc.blocks.first?.range.length == source.utf16.count)
}

@Test func longUnfinishedFence() {
    let body = String(repeating: "    let 漢字 = \"🍊\"\n", count: 40_000) + "end"
    let doc = MarkdownParser.parse("~~~swift\n" + body)
    #expect(doc.text == body)
    #expect(doc.blocks.count == 1)
    #expect(doc.blocks.first?.range == NSRange(location: 0, length: body.utf16.count))
}

@Test func malformedAndPartialInputsPreserveBounds() {
    let cases = [
        "", " \n  ", "[]()", "[broken](\u{0}", "###", "**unclosed `\r\n> ~~x", "\u{301}**👨‍👩‍👧‍👦**",
        "\n- \n- - end", "~~\n~~~~~\r\n\r\n", "[a][x]\n\n[x]: /ok", "🐶\n\n|a|b|\n|-|-|\n||🐶|",
        "```\n\u{0}abc\r\ndef\n```", "&#0; &#xD800; &#xFFFFFF; &lt; \u{202e}a",
    ]
    for input in cases {
        var source = ""
        for _ in 0...input.unicodeScalars.count {
            let doc = MarkdownParser.parse(source)
            let count = doc.text.utf16.count
            var end = -1
            for block in doc.blocks {
                #expect(block.range.location == end + 1)
                end = NSMaxRange(block.range)
                #expect(end <= count)
            }
            for span in doc.inlines {
                #expect(span.range.location >= 0 && NSMaxRange(span.range) <= count)
            }
            if let next = input.unicodeScalars.dropFirst(source.unicodeScalars.count).first {
                source.unicodeScalars.append(next)
            }
        }
    }
}

@Test func concurrentReplySnapshots() async {
    await withTaskGroup(of: Bool.self) { group in
        for i in 0..<64 {
            group.addTask {
                let doc = MarkdownParser.parse("**Reply \(i)**\n\n```swift\nprint(\(i))")
                return doc.text == "Reply \(i)\nprint(\(i))" && doc.inlines.count == 1
            }
        }
        for await valid in group { #expect(valid) }
    }
}
