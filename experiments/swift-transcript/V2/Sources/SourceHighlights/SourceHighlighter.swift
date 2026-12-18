import Foundation
import Synchronization

/// Compact immutable UTF-16 span, independent of the lifetime of the scanner.
public struct Highlight: Equatable, Sendable {
    private let begin: UInt32
    private let limitAndKind: UInt32

    init(_ start: Int, _ end: Int, _ kind: Int) {
        begin = UInt32(start)
        limitAndKind = UInt32(end) | UInt32(kind) << 24
    }

    public var range: NSRange {
        NSRange(location: Int(begin), length: Int(limitAndKind & 0x00ff_ffff) - Int(begin))
    }
    public var name: String { tokens[Int(limitAndKind >> 24)] }
}

/// Fully materialized range and name for a code block or its containing document.
public struct NamedHighlight: Equatable, Sendable {
    public let range: NSRange
    public let name: String

    public init(range: NSRange, name: String) {
        self.range = range
        self.name = name
    }
}

public enum HighlightError: Error, Equatable {
    case sourceTooLarge, invalidOutput, invalidOffset, exhausted
}

/// Reuses buffers across calls and serializes access to one scanner.
/// Each input is a complete snapshot, including for unfinished fences.
public final class SourceHighlighter: Sendable {
    public static let maximumSourceBytes = 1 << 20
    private let state = Mutex(LexingState())

    public init() {}

    public func highlight(_ source: String, language: String) throws -> [Highlight] {
        try perform(source, language, empty: []) { state, bytes in
            var result = [Highlight]()
            state.convert(bytes, into: &result, make: Highlight.init)
            return result
        }
    }

    /// Append to the destination in display coordinates without building
    /// a temporary array of compact tokens for this fence.
    public func appendNamed(_ source: String, language: String, offset: Int = 0,
                            to output: inout [NamedHighlight]) throws {
        guard offset >= 0, offset <= Int.max - source.utf8.count else { throw HighlightError.invalidOffset }
        try perform(source, language, empty: ()) { state, bytes in
            state.convert(bytes, into: &output) { start, end, kind in
                NamedHighlight(range: NSRange(location: start + offset, length: end - start), name: tokens[kind])
            }
        }
    }

    /// Diagnostic count of merged UTF-8 runs, before display conversion.
    public func rawCount(_ source: String, language: String) throws -> Int {
        try perform(source, language, empty: 0) { state, _ in state.count }
    }

    private func languageID(_ language: String) -> UInt8? {
        if language.utf8.allSatisfy({ $0 < 128 }), let id = aliases[language] { return id }
        let words = language.utf8.split(maxSplits: 1) {
            $0 == 32 || $0 == 9 || $0 == 10 || $0 == 12 || $0 == 13
        }
        guard let tag = words.first, tag.allSatisfy({ $0 < 128 }) else { return nil }
        return aliases[String(decoding: tag, as: UTF8.self).lowercased()]
    }

    private func perform<T: Sendable>(
        _ source: String, _ language: String, empty: T,
        finish: (borrowing LexingState, UnsafeBufferPointer<UInt8>) -> T
    ) throws -> T {
        guard !source.isEmpty, !language.isEmpty, language.utf8.count <= 256 else { return empty }
        guard source.utf8.count <= Self.maximumSourceBytes else { throw HighlightError.sourceTooLarge }
        guard let id = languageID(language), id != 0 else { return empty }
        var source = source
        return try source.withUTF8 { bytes in
            try state.withLock { state in
                do {
                    try state.scan(bytes, id)
                    let value = finish(state, bytes)
                    if state.mem.count + state.runs.count * 4 > 2 << 20 { state = LexingState() }
                    return value
                } catch {
                    state = LexingState()
                    throw error
                }
            }
        }
    }
}
