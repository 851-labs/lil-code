import AppKit
import Testing

@testable import LilCodeTranscript

@Test func codeLinePositionsMatchUTF16() {
    let lines = ["", "A", "🌱", "e\u{301}", "𐐀🧑‍💻", "\u{301}", "\r", "\u{2028}", "\u{0}世界", ""]
    for count in [1, 2, 97] {
        let source = Array(repeating: lines, count: count).flatMap { $0 }.joined(separator: "\n")
        var expected = [NSRange]()
        var lower = 0
        for (i, unit) in source.utf16.enumerated() where unit == 10 {
            expected.append(NSRange(location: lower, length: i - lower))
            lower = i + 1
        }
        expected.append(NSRange(location: lower, length: source.utf16.count - lower))
        for text in [source, (source as NSString) as String] {
            let index = FragmentIndex(TextBody(text: text, kind: .code("swift")))
            #expect(index.ranges == expected)
            #expect(index.heights.count == expected.count)
        }
    }
}

@Test func codeFragmentsKeepGraphemesAtPageBoundaries() {
    let prefix = String(repeating: "x", count: 383)
    let source = prefix + "🧑‍💻" + prefix + "e\u{301}" + prefix
    let pages = FragmentIndex(TextBody(text: source, kind: .code("swift")))
    let parts = pages.ranges.map { (source as NSString).substring(with: $0) }
    #expect(parts == [prefix + "🧑‍💻", prefix + "e\u{301}", prefix])
    #expect(source.utf8.elementsEqual(parts.joined().utf8))
}

@Test @MainActor func changingOneScalarNeverReusesStaleHighlights() throws {
    _ = NSApplication.shared
    let theme = TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!)
    let renderer = TranscriptRenderer(history: [], reply: [], theme: theme)
    let size = CGSize(width: 580, height: 300)
    let lead = "# Header 🌍\n\n"
    let after = "\n~~~\n\n**Done**"
    for (i, scalar) in ["é", "ê", "東", "松", "🌱", "🌲", "e\u{301}", "e\u{300}", "", "🏳️‍🌈"].enumerated() {
        let code = "let title = 12 // " + scalar
        let source = lead + "~~~swift\n" + code + after
        let rebuilt = renderer.replaceMarkdownReply("live", source: source)
        #expect(rebuilt == (i == 0 ? 3 : 2))
        let frame = try renderer.render(size: size)
        #expect(frame.metrics.syntaxScans == 1 && frame.metrics.coloredSpans > 0)
        let row = try #require(renderer.mounts["live/1"])
        #expect(row.row.node.plain.utf8.elementsEqual(code.utf8))
        #expect(row.tokens.last?.range.upperBound == code.utf16.count)
        #expect(renderer.replyMatches(TranscriptBlock.markdown("live", source: source)))
        #expect(renderer.replaceMarkdownReply("live", source: source) == 0)
        let warm = try renderer.render(size: size)
        #expect(warm.metrics.syntaxScans == 0 && renderer.mounts["live/1"] === row)
    }
}

@Test @MainActor func codeAfterMixedUnicodeKeepsItsOwnCoordinatesWhileStreaming() throws {
    _ = NSApplication.shared
    let theme = TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!)
    let renderer = TranscriptRenderer(history: [], reply: [], theme: theme)
    let lead = "🧑‍💻\n\n---\n\n> **東京**\n\n~~~python\n"
    let code = "name = 'e\u{301} 🌍'\nprint(name)"
    for index in code.unicodeScalars.indices {
        let prefix = String(code.unicodeScalars[...index])
        let source = lead + prefix
        renderer.replaceMarkdownReply("live", source: source)
        #expect(renderer.replyMatches(TranscriptBlock.markdown("live", source: source)))
        let frame = try renderer.render(size: CGSize(width: 500, height: 360))
        #expect(frame.metrics.syntaxFailures == 0)
        let displayed = prefix.hasSuffix("\n") ? String(prefix.dropLast()) : prefix
        let selection = TranscriptSelection(
            TextPosition("live/3", 0), TextPosition("live/3", displayed.utf16.count))
        #expect(renderer.copy(selection).utf8.elementsEqual(displayed.utf8))
    }
}
