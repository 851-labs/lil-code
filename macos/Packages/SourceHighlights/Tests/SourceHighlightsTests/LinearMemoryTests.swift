import Testing
@testable import SourceHighlights

private func buffer(_ count: Int) -> LexingState {
    var state = LexingState()
    state.storage = LexerStorage(count: count)
    state.mem.initializeMemory(as: UInt8.self, repeating: 0)
    return state
}

@Test func unalignedLexerWords() throws {
    let state = buffer(32)
    let pattern = SIMD16<UInt8>(0x80, 0xfe, 2, 3, 4, 5, 6, 0xf7, 8, 9, 10, 11, 12, 13, 14, 15)
    for base: Int32 in 0...15 {
        try state.store(pattern, at: base, offset: 1)
        let start = base + 1
        #expect(try state.load(UInt8.self, at: start) == 0x80)
        #expect(try state.load(UInt16.self, at: start) == 0xfe80)
        #expect(try state.load(Int16.self, at: start) == -384)
        #expect(try state.load(Int32.self, at: start) == 0x0302_fe80)
        #expect(try state.load(Int64.self, at: start) == Int64(bitPattern: 0xf706_0504_0302_fe80))
        try state.store(Int64(-1), at: start)
        try state.store(Int32(0x0302_fe80), at: start)
        try state.store(UInt16(0x0504), at: start, offset: 4)
        try state.store(UInt8(6), at: start, offset: 6)
        try state.store(UInt8(0xf7), at: start, offset: 7)
        #expect(try state.load(SIMD16<UInt8>.self, at: base, offset: 1) == pattern)
    }
}

@Test func lexerWordBounds() throws {
    let state = buffer(16)
    func check<T: LexerWord & Equatable>(_ word: T) throws {
        let last = Int32(state.mem.count - MemoryLayout<T>.size)
        try state.store(word, at: last)
        #expect(try state.load(T.self, at: 0, offset: UInt32(last)) == word)
        let original = Array(state.mem)
        for (base, offset): (Int32, UInt32) in [(last, 1), (-1, 1), (1, .max), (.min, 0), (-1, .max)] {
            #expect(throws: HighlightError.invalidOutput) {
                _ = try state.load(T.self, at: base, offset: offset)
            }
            #expect(throws: HighlightError.invalidOutput) {
                try state.store(word, at: base, offset: offset)
            }
        }
        #expect(Array(state.mem) == original)
    }
    try check(UInt8.max)
    try check(UInt16.max)
    try check(Int16.min)
    try check(Int32.min)
    try check(Int64.min)
    try check(SIMD16<UInt8>(repeating: 0x42))
}

@Test func overlappingLexerMoves() throws {
    let state = buffer(8)
    let original: [UInt8] = Array(0..<8)
    for length in 0...8 {
        for from in 0...(8 - length) {
            for to in 0...(8 - length) {
                original.withUnsafeBytes { state.mem.copyMemory(from: $0) }
                var expected = original
                expected.replaceSubrange(to..<(to + length), with: original[from..<(from + length)])
                try state.moveBytes(from: Int32(from), to: Int32(to), count: Int32(length))
                #expect(Array(state.mem) == expected)
            }
        }
    }
}

@Test func bulkLexerBounds() throws {
    let empty = LexingState()
    try empty.moveBytes(from: 0, to: 0, count: 0)
    try empty.fillBytes(at: 0, with: 42, count: 0)

    let state = buffer(5)
    try state.fillBytes(at: 1, with: 0xab, count: 4)
    try state.fillBytes(at: 5, with: 0, count: 0)
    for (base, size): (Int32, Int32) in [(6, 0), (5, 1), (4, 2), (-1, 0), (0, -1), (.min, .min)] {
        #expect(throws: HighlightError.invalidOutput) {
            try state.moveBytes(from: base, to: 0, count: size)
        }
        #expect(throws: HighlightError.invalidOutput) {
            try state.moveBytes(from: 0, to: base, count: size)
        }
        #expect(throws: HighlightError.invalidOutput) {
            try state.fillBytes(at: base, with: 1, count: size)
        }
    }
    #expect(Array(state.mem) == [0, 0xab, 0xab, 0xab, 0xab])
}

@Test func lookaheadRespectsBothLimits() throws {
    var state = buffer(4)
    state.fuel = 12
    try state.store(UInt8(42), at: 3)
    state.setEnd(3)
    #expect(try state.peek(3) == 0)
    state.setEnd(4)
    #expect(try state.peek(3) == 42)
    #expect(try state.peek(-1) == 0)
    state.setEnd(5)
    #expect(throws: HighlightError.invalidOutput) { _ = try state.peek(4) }
    #expect(try state.peek(3) == 42)
    #expect(try state.peek(5) == 0)
    state.setEnd(0)
    #expect(try state.peek(3) == 0)
}

@Test func exactSourceLimitAndReuse() throws {
    let lexer = SourceHighlighter()
    let text = String(repeating: "a", count: SourceHighlighter.maximumSourceBytes)
    let small = "let x = 1"
    let first = try lexer.highlight(small, language: "swift")
    let large = try lexer.highlight(text, language: "swift")
    #expect(large.count == 1)
    #expect(large.first?.range.location == 0)
    #expect(large.first?.range.length == SourceHighlighter.maximumSourceBytes)
    #expect(try lexer.highlight(small, language: "swift") == first)
}
