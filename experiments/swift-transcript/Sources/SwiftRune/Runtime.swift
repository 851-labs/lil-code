// Swift adaptation of Rune's rt.rs, env.rs and lib.rs for one-shot records.
// Copyright (c) 2026 Anomaly. See Rune.md for attribution and licenses.
import Foundation

public struct SwiftSpan: Equatable, Sendable {
    // The 1 MiB source limit leaves a spare byte in each UTF-16 offset.
    // Keep the capture kind interned and expose the display API directly.
    private let start: UInt32
    private let limitAndKind: UInt32

    init(start: Int, end: Int, kind: Int) {
        self.start = UInt32(start)
        self.limitAndKind = UInt32(end) | (UInt32(kind) << 24)
    }

    public var range: NSRange {
        NSRange(location: Int(start), length: Int(limitAndKind & 0x00ff_ffff) - Int(start))
    }

    public var name: String { tokens[Int(limitAndKind >> 24)] }
}

public enum SwiftRuneError: Error, Equatable {
    case sourceTooLarge, invalidOutput, exhausted
}

/// Serial, reusable lexer. Each call supplies a complete code snapshot.
public final class SwiftHighlighter {
    public static let maximumSourceBytes = 1 << 20
    private let lock = NSLock()
    private var fuel = 0
    var testFuelLimit: Int?
    private var mem = UnsafeMutableRawBufferPointer(start: nil, count: 0)
    var g = Globals()
    var depth = 0
    var memPages: Int32 { Int32(mem.count >> 16) }

    public init() {}

    deinit { mem.deallocate() }

    private func reset() {
        mem.deallocate()
        mem = .init(start: nil, count: 0)
        g = Globals()
    }

    private func languageID(_ language: String) -> UInt8? {
        // Fast path for the common, already-normalized fence name.
        if language.utf8.allSatisfy({ $0 < 128 }), let id = aliases[language] { return id }
        let words = language.utf8.split(maxSplits: 1) {
            $0 == 32 || $0 == 9 || $0 == 10 || $0 == 12 || $0 == 13
        }
        guard let tag = words.first, tag.allSatisfy({ $0 < 128 }) else { return nil }
        // PLAIN_TAGS in auto.rs intersects ALIASES only for ID 0 and
        // the six disabled aliases excluded during generation.
        return aliases[String(decoding: tag, as: UTF8.self).lowercased()]
    }

    public func highlight(_ source: String, language: String) throws -> [SwiftSpan] {
        try perform(source, language: language, empty: []) { try unpack($0) }
    }

    /// Number of six-byte UTF-8 runs before line splitting, including untyped runs.
    public func highlightRaw(_ source: String, language: String) throws -> Int {
        try perform(source, language: language, empty: 0) { _ in
            try records().count / 6
        }
    }

    private func perform<T>(
        _ source: String, language: String, empty: T,
        finish: (UnsafeBufferPointer<UInt8>) throws -> T
    ) throws -> T {
        guard !source.isEmpty, !language.isEmpty, language.utf8.count <= 256 else { return empty }
        guard source.utf8.count <= Self.maximumSourceBytes else { throw SwiftRuneError.sourceTooLarge }
        guard let id = languageID(language), id != 0 else { return empty }
        var source = source
        return try lock.withLock {
            do {
                return try source.withUTF8 { bytes in
                    try scan(bytes, id)
                    let result = try finish(bytes)
                    if memPages > 32 { reset() }
                    return result
                }
            } catch {
                reset()
                throw error
            }
        }
    }

    private func scan(_ source: UnsafeBufferPointer<UInt8>, _ language: UInt8) throws {
        let start = Int(g.g145)
        let pages = Int32((start + source.count + 96 + 65535) >> 16)
        if mem.isEmpty {
            guard grow(max(2, pages)) >= 0 else { throw SwiftRuneError.invalidOutput }
            initialMemory.withUnsafeBytes { mem.copyMemory(from: $0) }
        } else if pages > memPages {
            guard grow(pages - memPages) >= 0 else { throw SwiftRuneError.invalidOutput }
        }
        UnsafeMutableRawBufferPointer(rebasing: mem[start...]).copyMemory(from: UnsafeRawBufferPointer(source))
        mem[start + source.count] = 0
        mem[0] = language
        mem[1] = 3
        try st32(0, 2, Int32(source.count))
        fuel = testFuelLimit ?? ((1 << 22) + 32 * mem.count)
        try f804()
    }

    private func records() throws -> (offset: Int, count: Int) {
        let offset = Int(UInt32(bitPattern: try ld32(0, 6)))
        let count = Int(UInt32(bitPattern: try ld32(0, 10)))
        guard offset + count <= mem.count, count % 6 == 0 else { throw SwiftRuneError.invalidOutput }
        return (offset, count)
    }

    // Fuse Pierre's records conversion (f80) and Rune's line splitting.
    // Six-byte input runs use UTF-8 ends and 16-bit token IDs. Advancing
    // entire scalars preserves f80's count of leading bytes plus a second
    // UTF-16 unit for four-byte sequences, even on split boundaries.
    private func unpack(_ source: UnsafeBufferPointer<UInt8>) throws -> [SwiftSpan] {
        let (offset, count) = try records()
        var output: [SwiftSpan] = []
        output.reserveCapacity(count / 6)
        var unit = 0, byte = 0, previousKind = 0
        var p = offset
        while p < offset + count {
            let end = Int(mem.loadUnaligned(fromByteOffset: p, as: UInt32.self))
            let kind = Int(mem.loadUnaligned(fromByteOffset: p + 4, as: UInt16.self))
            p += 6
            guard byte < end && byte < source.count else { continue }
            let typed = kind > 0 && kind < tokens.count
            var start = unit
            if typed && kind == previousKind {
                // A zero-width intervening record can expose equal kinds.
                start = output.removeLast().range.location
            }
            while byte < end && byte < source.count {
                let b = source[byte]
                if b == 10 || b == 13 {
                    if typed && unit > start {
                        output.append(SwiftSpan(start: start, end: unit, kind: kind))
                    }
                    start = unit + 1
                }
                byte += b < 128 ? 1 : b < 224 ? 2 : b < 240 ? 3 : 4
                unit += b < 240 ? 1 : 2
            }
            if typed && unit > start {
                output.append(SwiftSpan(start: start, end: unit, kind: kind))
                previousKind = kind
            } else {
                previousKind = 0
            }
        }
        return output
    }

    @inline(__always) func tick() throws {
        fuel &-= 1
        if fuel < 0 { throw SwiftRuneError.exhausted }
    }

    // A 1 MiB snapshot needs at most one six-byte record per byte
    // plus scratch. Reject excessive allocations in experimental code.
    func grow(_ pages: Int32) -> Int32 {
        let old = memPages
        guard pages >= 0, pages <= 1024 - old else { return -1 }
        if pages == 0 { return old }
        let next = UnsafeMutableRawBufferPointer.allocate(byteCount: Int(old + pages) << 16, alignment: 16)
        if !mem.isEmpty { next.copyMemory(from: UnsafeRawBufferPointer(mem)) }
        next.baseAddress!.advanced(by: mem.count).initializeMemory(
            as: UInt8.self, repeating: 0, count: next.count - mem.count)
        mem.deallocate()
        mem = next
        return old
    }

    @inline(__always) private func checked(_ address: Int32, _ offset: Int, _ size: Int) throws -> Int {
        // Only nonnegative, constant UInt32 offsets from the generated code.
        let start = Int(UInt32(bitPattern: address)) + offset
        guard start >= 0, start + size <= mem.count else { throw SwiftRuneError.invalidOutput }
        return start
    }

    func copy(_ dst: Int32, _ src: Int32, _ length: Int32) throws {
        let n = Int(UInt32(bitPattern: length))
        let d = try checked(dst, 0, n)
        let s = try checked(src, 0, n)
        // Raw pointer copy permits overlap.
        mem.baseAddress!.advanced(by: d).copyMemory(from: mem.baseAddress!.advanced(by: s), byteCount: n)
    }

    func fill(_ dst: Int32, _ value: Int32, _ length: Int32) throws {
        let n = Int(UInt32(bitPattern: length))
        let d = try checked(dst, 0, n)
        mem.baseAddress!.advanced(by: d).initializeMemory(
            as: UInt8.self, repeating: UInt8(truncatingIfNeeded: value), count: n)
    }

    private func scalar(_ ptr: Int32, _ len: Int32) -> Unicode.Scalar? {
        guard len > 0, let p = try? checked(ptr, 0, Int(len)) else { return nil }
        return String(validating: mem[p..<(p + Int(len))], as: UTF8.self)?.unicodeScalars.first
    }

    func is_id_start(_ ptr: Int32, _ len: Int32) -> Int32 {
        guard let c = scalar(ptr, len) else { return 0 }
        return Int32(identifierFlags(c) & 1)
    }

    func is_id_continue(_ ptr: Int32, _ len: Int32) -> Int32 {
        guard let c = scalar(ptr, len) else { return 0 }
        return c == "\u{200C}" || c == "\u{200D}" || identifierFlags(c) & 2 != 0 ? 1 : 0
    }

    // Only built-in lexers are active.
    func fence_language(_: Int32, _: Int32) -> Int32 { 0 }
    func fence_lex(_: Int32, _: Int32, _: Int32, _: Int32, _: Int32, _: Int32) -> Int32 { 0 }
    func lex_line(_: Int32, _: Int32, _: Int32, _: Int32, _: Int32) -> Int32 { 0 }

    // macOS targets are little endian.
    @inline(__always) func ld8u(_ a: Int32, _ off: Int) throws -> Int32 {
        Int32(mem.loadUnaligned(fromByteOffset: try checked(a, off, 1), as: UInt8.self))
    }
    @inline(__always) func st8(_ a: Int32, _ off: Int, _ value: Int32) throws {
        mem.storeBytes(of: UInt8(truncatingIfNeeded: value), toByteOffset: try checked(a, off, 1), as: UInt8.self)
    }
    @inline(__always) func ld16u(_ a: Int32, _ off: Int) throws -> Int32 {
        Int32(mem.loadUnaligned(fromByteOffset: try checked(a, off, 2), as: UInt16.self))
    }
    @inline(__always) func st16(_ a: Int32, _ off: Int, _ value: Int32) throws {
        mem.storeBytes(of: UInt16(truncatingIfNeeded: value), toByteOffset: try checked(a, off, 2), as: UInt16.self)
    }
    @inline(__always) func ld16s(_ a: Int32, _ off: Int) throws -> Int32 {
        Int32(mem.loadUnaligned(fromByteOffset: try checked(a, off, 2), as: Int16.self))
    }
    @inline(__always) func ld32(_ a: Int32, _ off: Int) throws -> Int32 {
        mem.loadUnaligned(fromByteOffset: try checked(a, off, 4), as: Int32.self)
    }
    @inline(__always) func st32(_ a: Int32, _ off: Int, _ value: Int32) throws {
        mem.storeBytes(of: value, toByteOffset: try checked(a, off, 4), as: Int32.self)
    }
    @inline(__always) func ld64(_ a: Int32, _ off: Int) throws -> Int64 {
        mem.loadUnaligned(fromByteOffset: try checked(a, off, 8), as: Int64.self)
    }
    @inline(__always) func st64(_ a: Int32, _ off: Int, _ value: Int64) throws {
        mem.storeBytes(of: value, toByteOffset: try checked(a, off, 8), as: Int64.self)
    }
    @inline(__always) func ld128(_ a: Int32, _ off: Int) throws -> SIMD16<UInt8> {
        mem.loadUnaligned(fromByteOffset: try checked(a, off, 16), as: SIMD16<UInt8>.self)
    }
    @inline(__always) func st128(_ a: Int32, _ off: Int, _ value: SIMD16<UInt8>) throws {
        mem.storeBytes(of: value, toByteOffset: try checked(a, off, 16), as: SIMD16<UInt8>.self)
    }
}
