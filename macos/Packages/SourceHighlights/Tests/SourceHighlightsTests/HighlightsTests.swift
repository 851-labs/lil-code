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
        _ = try state.load(UInt8.self, at: -1)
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

@Test func everyIdentifierLaneAndExtraByte() {
    for extra in UInt8.min...UInt8.max {
        for value in UInt8.min...UInt8.max {
            let isLetter = (value | 32) &- 97 <= 25
            let accepted = isLetter || value &- 48 <= 9 || value == 95 || value == extra || value >= 128
            var input = SIMD16<UInt8>(repeating: 97)
            for position in 0..<16 {
                input[position] = value
                if identifierLength(input, extra) != (accepted ? 16 : position) {
                    Issue.record("Incorrect identifier stop for byte \(value), extra \(extra) at \(position)")
                    return
                }
                input[position] = 97
            }
        }
    }
}

@Test func everyMask() {
    for bits in 0...65535 {
        var data = SIMD16<UInt8>.zero
        for i in 0..<16 {
            data[i] = UInt8(((bits >> i) & 1) << 7 | ((bits + 37 * i) & 127))
        }
        if bitmask(data) != Int32(bits) {
            Issue.record("Incorrect SIMD mask for \(bits)")
            return
        }
    }
}

@Test func displayEventsAtEveryAlignment() throws {
    // A single spanning run forces conversion across scalar and line edges.
    // Compare against Foundation's offsets for exact UTF-16 agreement.
    for padding in 0..<32 {
        let prefix = String(repeating: "x", count: padding)
        let text = prefix + "éन🔭\r\na\r東京\n\n👩🏽‍💻e\u{301}\n" + prefix
        let expected = (text as NSString).components(separatedBy: CharacterSet(charactersIn: "\r\n"))
        var ranges = [NSRange](), cursor = 0
        for segment in expected {
            let size = segment.utf16.count
            if size > 0 { ranges.append(NSRange(location: cursor, length: size)) }
            cursor += size + 1
        }
        var state = LexingState()
        state.fuel = 100
        try state.emit(4, inputBase, inputBase + Int32(text.utf8.count))
        let bytes = Array(text.utf8)
        var result = [Highlight]()
        bytes.withUnsafeBufferPointer { state.convert($0, into: &result, make: Highlight.init) }
        #expect(result.map(\.range) == ranges)
        #expect(result.allSatisfy { $0.name == "comment" })
    }
}

@Test func orderedDocumentRegions() throws {
    let engine = SourceHighlighter()
    let code = ["let value = \"αβ\"", "const x = '🔭';\r\n", "id = 2"]
    let tags = ["swift", "ts", "python"]
    for padding in 0..<32 {
        var text = String(repeating: "🪴", count: padding) + "e\u{301}\n"
        var regions = [CodeRegions.Region]()
        var expected = [NamedHighlight]()
        for (i, snippet) in code.enumerated() {
            let offset = text.utf16.count
            text += snippet + "\n 👋🏽 \n"
            let range = NSRange(location: offset, length: snippet.utf16.count)
            regions.append(.init(range: range, language: tags[i]))
            try engine.appendNamed(snippet, language: tags[i], offset: offset, to: &expected)
        }
        let document = try CodeRegions(text, regions: regions)
        #expect(try engine.highlight(in: document) == expected)
        for i in regions.indices { #expect(document[i].utf8.elementsEqual(code[i].utf8)) }
        #expect(throws: HighlightError.invalidOffset) {
            try CodeRegions(text, regions: regions.reversed())
        }
    }
}

@Test func rejectInvalidUTF16Regions() throws {
    for (location, length) in [(-1, 0), (1, 1), (0, 1), (2, -1), (2, 2), (2, Int.max), (Int.max, 1)] {
        let r = CodeRegions.Region(range: NSRange(location: location, length: length), language: "swift")
        #expect(throws: HighlightError.invalidOffset) { try CodeRegions("👋x", regions: [r]) }
    }
    let combining = CodeRegions.Region(range: NSRange(location: 1, length: 1), language: "text")
    #expect(try CodeRegions("e\u{301}", regions: [combining])[0] == "\u{301}")
}

@Test func countLineTransitionsAtBlockEdges() {
    for padding in 0..<32 {
        for gap in [1, 2, 3, 15, 16, 17, 49] {
            var source = String(repeating: "a", count: padding)
            for i in 0..<33 {
                source += String(repeating: i % 2 == 0 ? "\r" : "\n", count: gap)
                source += i % 3 == 0 ? "🌟" : "a"
            }
            source += "\r\n\n\r"
            #expect(source.withUTF8 { lineTransitions($0) } == 33)
        }
    }
}

@Test func denseAndSparseLines() throws {
    let engine = SourceHighlighter()
    let code = String(repeating: "/* a\r\nb\rc\n */\n", count: 2048)
    let spans = try engine.highlight(code, language: "swift")
    #expect(spans.count == 8192)
    #expect(spans.allSatisfy { $0.name == "comment" })
    let blank = String(repeating: "\r\n", count: 100_000)
    #expect(try engine.highlight(blank, language: "swift").isEmpty)
}
