import CryptoKit
import Foundation
import RuneHighlights
import SourceHighlights
import SwiftRune

enum CheckError: Error {
    case unexpectedCatalog, badInputs, mismatch(String), unexpectedCount, usage
}

struct Positioned: Equatable {
    let range: NSRange
    let name: String
}

struct Engines {
    let rust: RuneHighlighter
    let first = SwiftHighlighter()
    let direct = SourceHighlighter()
    let wasm: WasmHighlights

    init(library: URL, inputs: URL) throws {
        rust = try RuneHighlighter(libraryURL: library)
        wasm = try WasmHighlights(directory: inputs)
    }

    // The reference and V1 APIs return complete arrays. In V1, materialize
    // both public fields into owned storage exactly as in the first benchmark.
    @inline(never)
    func firstNamed(_ source: String, _ tag: String) throws -> [Positioned] {
        try first.highlight(source, language: tag).map { Positioned(range: $0.range, name: $0.name) }
    }

    @inline(never)
    func directNamed(_ source: String, _ tag: String) throws -> [NamedHighlight] {
        var captures = [NamedHighlight]()
        try direct.appendNamed(source, language: tag, to: &captures)
        return captures
    }

    /// Check each UTF-16 range and kind in order, both public output forms
    /// and the two Swift scanners' internal run counts. Never time a mismatch.
    func compare(_ text: String, _ tag: String, _ id: String) throws -> Int {
        let baseline = try rust.highlight(text, language: tag)
        let old = try firstNamed(text, tag)
        let compact = try direct.highlight(text, language: tag)
        let stored = try directNamed(text, tag)
        let web = try wasm.highlight(text, language: tag)
        let count = baseline.count
        guard old.count == count, compact.count == count, stored.count == count, web.count == count,
              try first.highlightRaw(text, language: tag) == direct.rawCount(text, language: tag)
        else { throw CheckError.mismatch("counts in " + id) }
        let units = Array(text.utf16)
        var previous = 0
        for (i, expected) in baseline.enumerated() {
            let r = expected.range
            guard r.length > 0, r.location >= previous, r.upperBound <= units.count,
                  !(0xDC00...0xDFFF).contains(units[r.location]),
                  r.upperBound == units.count || !(0xDC00...0xDFFF).contains(units[r.upperBound]),
                  !units[r.location..<r.upperBound].contains(where: { $0 == 10 || $0 == 13 }),
                  r == old[i].range, r == compact[i].range, r == stored[i].range, r == web[i].range,
                  expected.name == old[i].name, expected.name == compact[i].name,
                  expected.name == stored[i].name, expected.name == web[i].name
            else { throw CheckError.mismatch("span \(i) in " + id) }
            previous = r.upperBound
        }
        return count
    }
}

struct Report: Encodable {
    var cases = 0, nonempty = 0, empty = 0, rejected = 0, spans = 0
    var languages = 0, kinds = 0
    var groups = [String: Int]()
}

private func rejected<T>(_ action: () throws -> T) throws -> Bool {
    do { _ = try action() }
    catch RuneError.sourceTooLarge { return true }
    catch SwiftRuneError.sourceTooLarge { return true }
    catch HighlightError.sourceTooLarge { return true }
    catch WasmFailure.sourceTooLarge { return true }
    return false
}

func check(_ engines: Engines, library: URL) throws {
    let catalog = try Catalog(library: library)
    var report = Report()
    var failure: Error?
    var languages = Set<String>()
    var kinds = Set<String>()
    visitProbes(catalog, core: false) { probe in
        if failure != nil { return }
        do {
            report.cases += 1
            report.groups[probe.group, default: 0] += 1
            let text = probe.source, tag = probe.tag
            if probe.expectation == .tooLarge {
                guard try rejected({ try engines.rust.highlight(text, language: tag) }),
                      try rejected({ try engines.firstNamed(text, tag) }),
                      try rejected({ try engines.direct.highlight(text, language: tag) }),
                      try rejected({ try engines.directNamed(text, tag) }),
                      try rejected({ try engines.wasm.highlight(text, language: tag) })
                else { throw CheckError.mismatch("size limit") }
                report.rejected += 1
                return
            }
            let n = try engines.compare(text, tag, "case \(report.cases) \(probe.group) \(tag)")
            if n == 0 {
                guard probe.expectation != .nonempty else { throw CheckError.mismatch("unexpected empty output") }
                report.empty += 1
            } else {
                guard probe.expectation != .plain else { throw CheckError.mismatch("unexpected spans") }
                report.nonempty += 1
                report.spans += n
                if probe.group == "language" { languages.insert(tag) }
                for span in try engines.rust.highlight(text, language: tag) { kinds.insert(span.name) }
            }
        } catch { failure = error }
    }
    if let failure { throw failure }
    report.languages = languages.count
    report.kinds = kinds.count
    guard report.cases == 69938, report.spans == 1427177, report.rejected == 2,
          languages.count == 186, kinds.isSubset(of: catalog.captures), kinds.count == 65
    else { throw CheckError.unexpectedCount }
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    print(String(decoding: try encoder.encode(report), as: UTF8.self))
}
