// CheckRune /absolute/path/to/.build/native/libRuneHighlights.dylib [--core]
// The optional --core flag limits coverage to the five primary languages
// when testing a partial generation. JSON goes to stdout, diagnostics to stderr.
import Foundation
import RuneHighlights
import SwiftRune

enum CheckError: Error { case unexpectedCatalog }

struct Counts: Encodable {
    var cases = 0
    var matched = 0
    var referenceSpans = 0
    var candidateSpans = 0
    var matchedNonempty = 0
    var matchedSourceTooLarge = 0
    var matchedEmpty = 0
}

struct Report: Encodable {
    let coreOnly: Bool
    var totals = Counts()
    var groups = [String: Counts]()
    var failureReasons = [String: Int]()
    var matchedCaptureKinds = [String: Int]()
    var unobservedCaptureKinds = [String]()
    var languagesExercised = 0
    var languagesWithoutReferenceSpans = [String]()
}

struct Capture: Equatable, CustomStringConvertible {
    let name: String
    let range: NSRange
    var description: String { "\(name)\(range)" }
}

func validate(_ spans: [Capture], _ units: [UInt16], _ catalog: Catalog) -> String? {
    // A combining sequence can span captures. Range(_:in:) would be
    // too strict here, so check UTF-16 scalar boundaries directly.
    func boundary(_ i: Int) -> Bool {
        i == units.count || !(0xDC00...0xDFFF).contains(units[i])
    }
    var cursor = 0
    for span in spans {
        let start = span.range.location
        let length = span.range.length
        guard start >= cursor, start <= units.count, length > 0, length <= units.count - start,
            boundary(start), boundary(start + length),
            !units[start..<(start + length)].contains(where: { $0 == 10 || $0 == 13 }),
            catalog.captures.contains(span.name)
        else { return "invalid \(span), previous end \(cursor)" }
        cursor = start + length
    }
    return nil
}

func stderr(_ message: String) {
    FileHandle.standardError.write(Data((message + "\n").utf8))
}

struct Checker {
    let catalog: Catalog
    let baseline: RuneHighlighter
    let candidate = SwiftHighlighter()
    var report: Report
    var languages = Set<String>()
    var colored = Set<String>()

    mutating func check(_ probe: Probe) {
        var group = report.groups[probe.group, default: Counts()]
        group.cases += 1
        report.totals.cases += 1
        defer { report.groups[probe.group] = group }
        let input = probe.source
        let tag = probe.tag
        if probe.group == "language" { languages.insert(tag) }
        var expected: [Capture] = []
        var actual: [Capture] = []
        var rejectedReference = false
        var rejectedCandidate = false
        do {
            expected = try baseline.highlight(input, language: tag).map { Capture(name: $0.name, range: $0.range) }
        } catch RuneError.sourceTooLarge {
            rejectedReference = true
        } catch {
            return fail(probe, "referenceError", "\(error)")
        }
        if !expected.isEmpty { colored.insert(tag) }
        group.referenceSpans += expected.count
        report.totals.referenceSpans += expected.count
        do {
            actual = try candidate.highlight(input, language: tag).map { Capture(name: $0.name, range: $0.range) }
        } catch SwiftRuneError.sourceTooLarge {
            rejectedCandidate = true
        } catch {
            return fail(probe, "candidateError", "\(error)")
        }
        group.candidateSpans += actual.count
        report.totals.candidateSpans += actual.count
        guard rejectedReference == rejectedCandidate, rejectedReference == (probe.expectation == .tooLarge) else {
            return fail(probe, "oversize", "rejected by reference \(rejectedReference), candidate \(rejectedCandidate)")
        }
        if probe.expectation == .plain && !expected.isEmpty || probe.expectation == .nonempty && expected.isEmpty {
            return fail(probe, "referenceControl", "unexpected reference count \(expected.count)")
        }
        let units = Array(input.utf16)
        if let reason = validate(expected, units, catalog) { return fail(probe, "referenceInvalid", reason) }
        if let reason = validate(actual, units, catalog) { return fail(probe, "candidateInvalid", reason) }
        guard expected == actual else {
            let common = min(expected.count, actual.count)
            let i = (0..<common).first { expected[$0] != actual[$0] } ?? common
            let reason = i == common ? "count" : (expected[i].range != actual[i].range ? "range" : "kind")
            let left = i == expected.count ? "end" : expected[i].description
            let right = i == actual.count ? "end" : actual[i].description
            return fail(probe, reason, "counts \(expected.count)/\(actual.count) at \(i), \(left) vs \(right)")
        }
        group.matched += 1
        report.totals.matched += 1
        if rejectedReference {
            group.matchedSourceTooLarge += 1
            report.totals.matchedSourceTooLarge += 1
        } else if expected.isEmpty {
            group.matchedEmpty += 1
            report.totals.matchedEmpty += 1
        } else {
            group.matchedNonempty += 1
            report.totals.matchedNonempty += 1
            for capture in expected { report.matchedCaptureKinds[capture.name, default: 0] += 1 }
        }
    }

    mutating func fail(_ probe: Probe, _ reason: String, _ detail: String) {
        report.failureReasons[reason, default: 0] += 1
        if report.totals.cases - report.totals.matched <= 12 {
            stderr("Case \(report.totals.cases) \(probe.group) \(probe.tag.debugDescription) \(reason) \(detail)")
            stderr(String(probe.source.prefix(180)).debugDescription)
        }
    }
}

let args = CommandLine.arguments
guard args.count == 2 || (args.count == 3 && args[2] == "--core") else {
    stderr("Usage: CheckRune path/to/.build/native/libRuneHighlights.dylib [--core]")
    exit(2)
}
do {
    let library = URL(fileURLWithPath: args[1])
    let catalog = try Catalog(library: library)
    let core = args.count == 3
    var checker = Checker(
        catalog: catalog, baseline: try RuneHighlighter(libraryURL: library), report: Report(coreOnly: core))
    visitProbes(catalog, core: core) { checker.check($0) }
    checker.report.unobservedCaptureKinds = catalog.captures.subtracting(checker.report.matchedCaptureKinds.keys)
        .sorted()
    checker.report.languagesExercised = checker.languages.count
    checker.report.languagesWithoutReferenceSpans = checker.languages.subtracting(checker.colored).sorted()
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
    print(String(decoding: try encoder.encode(checker.report), as: UTF8.self))
    if !checker.report.failureReasons.isEmpty { exit(1) }
} catch {
    stderr("Could not check Rune: \(error)")
    exit(2)
}
