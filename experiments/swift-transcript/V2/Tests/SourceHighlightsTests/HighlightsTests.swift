import Foundation
import Testing
@testable import SourceHighlights

@Test func independentStoredAndCompact() throws {
    let engine = SourceHighlighter()
    let code = "let greeting = \"Hello 🌊\" // 世界"
    let compact = try engine.highlight(code, language: "  SWIFT file")
    #expect(compact.map(\.name) == ["keyword.declaration", "variable", "operator", "string", "comment"])
    #expect(compact.map(\.range) == [NSRange(location: 0, length: 4), NSRange(location: 4, length: 9),
                                  NSRange(location: 13, length: 2), NSRange(location: 15, length: 11),
                                  NSRange(location: 26, length: 5)])
    var stored = [NamedHighlight]()
    try engine.appendNamed(code, language: "swift", offset: 7, to: &stored)
    #expect(stored == compact.map {
        NamedHighlight(range: NSRange(location: $0.range.location + 7, length: $0.range.length), name: $0.name)
    })
    #expect(MemoryLayout<Highlight>.stride == 8)
    #expect(MemoryLayout<NamedHighlight>.stride == 32)
}

@Test func resetAndLimits() throws {
    let engine = SourceHighlighter()
    let text = "foo(1)\r\n // 🎨"
    let first = try engine.highlight(text, language: "swift")
    #expect(!first.isEmpty)
    #expect(Set(aliases.values).subtracting([0]).count == 186)
    for tag in ["", "txt", "automatic", "adoc", "rst", "imba", "marko", "asciidoc", "restructuredtext"] {
        #expect(try engine.highlight(text, language: tag).isEmpty)
    }
    let huge = String(repeating: "🪴", count: 1 << 18)
    #expect(throws: HighlightError.sourceTooLarge) {
        try engine.highlight(huge + "!", language: "swift")
    }
    var stored = [NamedHighlight]()
    #expect(throws: HighlightError.invalidOffset) {
        try engine.appendNamed(text, language: "swift", offset: Int.max, to: &stored)
    }
    #expect(stored.isEmpty)
    #expect(try engine.highlight(text, language: "swift") == first)
}

@Test func boundedState() throws {
    var state = LexingState()
    do {
        try state.tick()
        Issue.record("An empty work budget should fail")
    } catch HighlightError.exhausted {}
    state.depth = 32
    do {
        try state.dispatch(163)
        Issue.record("A deeply nested lexer should stop")
    } catch HighlightError.exhausted {}
    do {
        _ = try state.ld8u(-1, 0)
        Issue.record("Addresses cannot wrap")
    } catch HighlightError.invalidOutput {}
}

@Test func splitScalarsAndNewlines() throws {
    let lexer = SourceHighlighter()
    for language in ["swift", "ts", "js", "rs", "py", "md"] {
        let source = "x = \"🌊\\\"e\u{301}\"\r\n/* 𐐀 */\n// \u{0}😀"
        var all = [NamedHighlight]()
        for end in source.unicodeScalars.indices {
            let prefix = String(source[..<end])
            let spans = try lexer.highlight(prefix, language: language)
            let before = all.count
            try lexer.appendNamed(prefix, language: language, offset: 6, to: &all)
            #expect(all.count - before == spans.count)
            #expect(spans == (try SourceHighlighter().highlight(prefix, language: language)))
            for (i, span) in spans.enumerated() {
                let part = (prefix as NSString).substring(with: span.range)
                #expect(!part.contains("\u{fffd}"))
                #expect(!part.utf8.contains(10) && !part.utf8.contains(13))
                #expect(span.name == all[i + before].name)
                #expect(span.range.location + 6 == all[i + before].range.location)
                #expect(span.range.length == all[i + before].range.length)
            }
        }
    }
}
