import Foundation
import Testing
@testable import SwiftRune

private struct NamedCapture: Equatable {
    let range: NSRange
    let name: String
}

@Test func namedUTF16Runs() throws {
    let lexer = SwiftHighlighter()
    let source = "let greeting = \"Hello 🌊\" // 世界"
    let spans = try lexer.highlight(source, language: "  SWIFT file")
    #expect(spans.map { NamedCapture(range: $0.range, name: $0.name) } == [
        NamedCapture(range: NSRange(location: 0, length: 4), name: "keyword.declaration"),
        NamedCapture(range: NSRange(location: 4, length: 9), name: "variable"),
        NamedCapture(range: NSRange(location: 13, length: 2), name: "operator"),
        NamedCapture(range: NSRange(location: 15, length: 11), name: "string"),
        NamedCapture(range: NSRange(location: 26, length: 5), name: "comment"),
    ])
    #expect(try lexer.highlightRaw(source, language: "swift") >= 5)
}

@Test func incompleteSnapshots() throws {
    let lexer = SwiftHighlighter()
    for language in ["swift", "ts", "js", "rs", "py"] {
        let source = "x = \"🌊\\\"e\u{301}\"\r\n/* 𐐀 */\n// \u{0}😀"
        for end in source.unicodeScalars.indices {
            let prefix = String(source[..<end])
            let result = try lexer.highlight(prefix, language: language)
            #expect(result == (try SwiftHighlighter().highlight(prefix, language: language)))
            var previous = 0
            let text = prefix as NSString
            for span in result {
                #expect(span.range.location >= previous && span.range.length > 0)
                #expect(span.range.upperBound <= text.length)
                let capture = text.substring(with: span.range)
                #expect(!capture.utf8.contains(10) && !capture.utf8.contains(13))
                #expect(!capture.contains("\u{fffd}"))
                previous = span.range.upperBound
            }
        }
    }
}

@Test func coverageAndLimits() throws {
    let lexer = SwiftHighlighter()
    #expect(Set(aliases.values).subtracting([0]).count == 186)
    for language in ["", "plain", "auto", "adoc", "imba", "marko", "rst", "unknown"] {
        #expect(try lexer.highlight("fn main() {}", language: language).isEmpty)
    }
    let oversized = String(repeating: "🦀", count: (1 << 18) + 1)
    #expect(throws: SwiftRuneError.sourceTooLarge) {
        try lexer.highlight(oversized, language: "rust")
    }
}

@Test func exhaustedLexerRecovers() throws {
    let lexer = SwiftHighlighter()
    let source = String(repeating: "let x = 1;\n", count: 64)
    lexer.testFuelLimit = 200
    #expect(throws: SwiftRuneError.exhausted) {
        try lexer.highlight(source, language: "rust")
    }
    lexer.testFuelLimit = nil
    let fresh = try SwiftHighlighter().highlight(source, language: "rust")
    #expect(!fresh.isEmpty)
    #expect(try lexer.highlight(source, language: "rust") == fresh)
}

@Test func recursiveDispatchGuard() throws {
    let lexer = SwiftHighlighter()
    lexer.depth = 32
    #expect(throws: SwiftRuneError.exhausted) {
        try lexer.call_indirect_0(163)
    }
    lexer.depth = 0
    #expect(try !lexer.highlight("let x = 1", language: "swift").isEmpty)
    #expect(lexer.depth == 0)
}

@Test func allHighBitPatterns() {
    for pattern in 0...65535 {
        var input = SIMD16<UInt8>.zero
        for i in 0..<16 {
            let low = (pattern &+ (i &* 37)) & 127
            input[i] = UInt8(low | (((pattern >> i) & 1) << 7))
        }
        if bitmask(input) != Int32(pattern) {
            Issue.record("Incorrect mask for pattern \(pattern)")
            return
        }
    }
}
