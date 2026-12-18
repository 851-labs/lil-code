import Foundation
import Testing

@testable import RuneHighlights

private func map(_ source: String, _ words: [UInt32]) throws -> [RuneToken] {
    var text = source
    return try text.withUTF8 { bytes in
        try words.withUnsafeBufferPointer {
            try RuneHighlighter.tokens(bytes: bytes, words: $0, names: ["none", "comment", "string"])
        }
    }
}

@Test func scalarBoundariesAndGaps() throws {
    let source = "A🌊\r\ne\u{301}世界\u{0}🇷🇴"
    var words = [UInt32]()
    var expected = [RuneToken]()
    var offset = 0
    var utf16 = 0
    for (index, scalar) in source.unicodeScalars.enumerated() {
        let string = String(scalar)
        if index != 2 && index != 3 {
            words += [UInt32(offset), UInt32(offset + string.utf8.count), 1]
            expected.append(
                RuneToken(range: NSRange(location: utf16, length: string.utf16.count), name: "comment"))
        }
        offset += string.utf8.count
        utf16 += string.utf16.count
    }
    #expect(try map(source, words) == expected)
    #expect(try map(source, []).isEmpty)
}

@Test func rejectMalformedSpans() {
    for words: [UInt32] in [
        [0, 1], [0, 0, 1], [1, 0, 1], [0, 6, 0], [0, 6, 3], [0, .max, 1],
        [0, 2, 1], [3, 5, 1], [0, 5, 1, 1, 6, 2], [5, 6, 1, 0, 1, 2],
    ] {
        #expect(throws: RuneError.invalidOutput) { try map("a🌊z", words) }
    }
}

@Test func missingOrUntrustedLibrary() {
    let missing = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    #expect(throws: RuneError.libraryUnavailable) {
        try RuneHighlighter(libraryURL: missing.appendingPathComponent(RuneHighlighter.libraryName))
    }
    #expect(throws: RuneError.libraryUnavailable) {
        try RuneHighlighter(libraryURL: missing.appendingPathComponent("other.dylib"))
    }
}

private func realLexer() throws -> RuneHighlighter {
    let package = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent()
    return try RuneHighlighter(libraryURL: package.appendingPathComponent(".build/native/libRuneHighlights.dylib"))
}

@Suite(.enabled(if: ProcessInfo.processInfo.environment["RUNE_NATIVE_TESTS"] == "1"))
struct NativeRuneTests {
    @Test func namedCapturesAndUTF16() throws {
        let lexer = try realLexer()
        for (language, code, kind, expected) in [
            ("Swift", "// 🧑‍🚀\r\nlet café = \"🌊\"\nfunc sum() -> Int { 4 }", "function.definition", "sum"),
            ("rs", "pub fn main() { // hi\n let μ = 42; }", "number", "42"),
            ("ts filename", "export const x = value => value + 2;", "variable.parameter", "value"),
            ("python", "def hello(x): return \"world\"", "keyword.control", "return"),
            ("json", "{\"key\":\"value\",\"flag\":true}", "boolean", "true"),
            ("sh", "echo \"status\" # msg", "comment", "# msg"),
        ] {
            let spans = try lexer.highlight(code, language: language)
            let source = code as NSString
            var end = 0
            for span in spans {
                #expect(span.range.location >= end && span.range.length > 0)
                end = NSMaxRange(span.range)
                #expect(end <= source.length)
            }
            let match = try #require(spans.first { $0.name == kind })
            #expect(source.substring(with: match.range).trimmingCharacters(in: .whitespaces) == expected)
        }
        let code = "let 🌱 = \"Δ☁️🌊\""
        let spans = try lexer.highlight(code, language: "swift")
        let quoted = try #require(spans.first { $0.name == "string" })
        #expect(quoted.range == (code as NSString).range(of: "\"Δ☁️🌊\""))
    }

    @Test func incompleteFencesDoNotPoisonTheNextCall() throws {
        let lexer = try realLexer()
        let source = "/* 🌊 /* */ */ let x = \"a\\(value)\"\r\nlet z = 2"
        let baseline = try lexer.highlight(source, language: "swift")
        #expect(!baseline.isEmpty)
        for i in 0..<source.count {
            _ = try lexer.highlight(String(source.prefix(i)), language: "swift")
        }
        for tag in ["", "plain", "txt", "unknown-language", "swift\u{0}xyz"] {
            #expect(try lexer.highlight(source, language: tag).isEmpty)
        }
        #expect(try lexer.highlight("", language: "rust").isEmpty)
        #expect(throws: RuneError.sourceTooLarge) {
            try lexer.highlight(
                String(repeating: "a", count: RuneHighlighter.maximumSourceBytes + 1), language: "swift")
        }
        #expect(try lexer.highlight(source, language: "swift") == baseline)
    }
}

@Test(.enabled(if: ProcessInfo.processInfo.environment["RUNE_BENCHMARK"] == "1"))
func benchmarkNativeRune() throws {
    let lexer = try realLexer()
    let line = "func hello(_ name: String) -> String { return \"🌊 \\(name)\" } // 你好\n"
    for target in [4096, 32768, 131072] {
        let code = String(repeating: line, count: (target + line.utf8.count - 1) / line.utf8.count)
        let count = try lexer.highlight(code, language: "swift").count
        #expect(count > 0)
        var times: [Double] = []
        for _ in 0..<100 {
            let start = DispatchTime.now().uptimeNanoseconds
            let spans = try lexer.highlight(code, language: "swift")
            times.append(Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000)
            #expect(spans.count == count)
        }
        times.sort()
        print(
            String(
                format: "Rune Swift %d bytes, %d spans, median %.3f ms, p95 %.3f ms", code.utf8.count, count,
                times[50], times[95]))
    }
}
