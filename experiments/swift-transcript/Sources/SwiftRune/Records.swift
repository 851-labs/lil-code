// Records-mode specializations of Pierre's f81, f82 and f94 in Rune.
// Copyright 2025 Pierre Computer Company and 2026 Anomaly. See Rune.md.
extension SwiftHighlighter {
    // The one-shot scanner sets mode 3. In that mode f92 fixes g60 to 1.
    // Emit a typed run via f70, merging adjacent runs of equal kind.
    @inline(__always)
    func f81(_ kind: Int32, _ start: Int32, _ end: Int32) throws {
        try tick()
        if UInt32(bitPattern: start) < UInt32(bitPattern: end) {
            try f70(kind, end)
        }
    }

    // Whitespace extends the preceding run or creates a leading untyped run.
    @inline(__always)
    func f82(_ start: Int32, _ end: Int32) throws {
        try tick()
        guard UInt32(bitPattern: start) < UInt32(bitPattern: end) else { return }
        if g.g8 > (try ld32(6, 0)) {
            try st32(g.g8 &- 6, 0, end &- g.g12)
        } else {
            try f70(0, end)
        }
    }

    // Leave the raw UTF-8 runs in place. The display pass handles UTF-16
    // mapping and CR/LF removal once, directly from the original source.
    func f94() throws {
        try tick()
        try st32(10, 0, g.g8 &- (try ld32(6, 0)))
    }
}
