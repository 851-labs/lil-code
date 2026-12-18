import Corpus
import CryptoKit
import DisplayChecks
import Foundation
import MarkdownBlocks
import RuneHighlights
import SwiftMarkdown
import SwiftRune

struct Pair {
    let phase: String
    let sample: Sample
    let units: Int
    let original: () throws -> Int
    let candidate: () throws -> Int
}

func cases(_ lib: URL) throws -> [Pair] {
    var pairs = [Pair]()
    let rune = try RuneHighlighter(libraryURL: lib)
    let swift = SwiftHighlighter()
    let packed = try PackedRune(lib)
    let raw = SwiftHighlighter()
    let replyRune = try RuneHighlighter(libraryURL: lib)
    let replySwift = SwiftHighlighter()

    var hash = SHA256()
    for sample in Corpus.samples {
        let text = sample.source
        for field in [sample.id, sample.group, sample.language ?? "", text] {
            hash.update(data: Data("\(field.utf8.count):".utf8))
            hash.update(data: Data(field.utf8))
        }
        if let language = sample.language {
            let a = try rune.highlight(text, language: language)
            let b = try swift.highlight(text, language: language)
            let flat = try materialize(text, language, swift)
            guard flat == a.map({ Positioned(range: $0.range, name: $0.name) })
            else { throw Failure.output(sample.id) }
            guard a.count == b.count, zip(a, b).allSatisfy({ $0.name == $1.name && $0.range == $1.range }),
                (sample.group == "controls") == a.isEmpty, try packed.count(text, language) == a.count
            else { throw Failure.output(sample.id) }
            // The raw stages have different output contracts. Gate them on named-span parity.
            pairs.append(Pair(phase: "lexer", sample: sample, units: a.count,
                original: { try packed.count(text, language) },
                candidate: { try raw.highlightRaw(text, language: language) }))
            pairs.append(Pair(phase: "captures", sample: sample, units: a.count,
                original: { try rune.highlight(text, language: language).count },
                candidate: { try swift.highlight(text, language: language).count }))
            pairs.append(Pair(phase: "named", sample: sample, units: a.count,
                original: { try rune.highlight(text, language: language).count },
                candidate: { try materialize(text, language, swift).count }))
        } else {
            let a = try referenceReply(text, replyRune)
            let b = try swiftReply(text, replySwift)
            guard hasValidRanges(b.doc), difference(a.doc, b.doc) == nil, a.spans == b.spans
            else { throw Failure.output(sample.id) }
            let units = a.doc.blocks.count + a.doc.inlines.count
            pairs.append(Pair(phase: "parser", sample: sample, units: units,
                original: { try md4c(text) },
                candidate: { SwiftMarkdown.MarkdownParser.parse(text).blocks.count }))
            pairs.append(Pair(phase: "document", sample: sample, units: units,
                original: {
                    let doc = MarkdownBlocks.MarkdownParser.parse(text)
                    return doc.blocks.count + doc.inlines.count
                },
                candidate: {
                    let doc = SwiftMarkdown.MarkdownParser.parse(text)
                    return doc.blocks.count + doc.inlines.count
                }))
            pairs.append(Pair(phase: "pipeline", sample: sample, units: units + a.spans.count,
                original: {
                    let reply = try referenceReply(text, replyRune)
                    return reply.doc.blocks.count + reply.doc.inlines.count + reply.spans.count
                },
                candidate: {
                    let reply = try swiftReply(text, replySwift)
                    return reply.doc.blocks.count + reply.doc.inlines.count + reply.spans.count
                }))
        }
    }
    let digest = hash.finalize().map { String(format: "%02x", $0) }.joined()
    guard digest == "dc4d1a699b2c6ec2e97126f84408d7f6ee31331f44a7b7eaeff7a64bb15e4cb4" else {
        throw Failure.output("corpus digest")
    }
    return pairs
}

struct Timing {
    let round: Int
    let index: Int
    let swiftFirst: Bool
    let reference: UInt64
    let candidate: UInt64
}

@inline(never)
func measure(_ body: () throws -> Int, checking units: Int?) throws -> UInt64 {
    let start = DispatchTime.now().uptimeNanoseconds
    let result = try body()
    let elapsed = DispatchTime.now().uptimeNanoseconds - start
    if let units, result != units { throw Failure.output("unstable result count") }
    return elapsed
}

func run() throws {
    guard CommandLine.arguments.count == 3, let rounds = Int(CommandLine.arguments[2]), (1...1000).contains(rounds)
    else { throw Failure.usage }
    let pairs = try cases(URL(fileURLWithPath: CommandLine.arguments[1]))
    var records = [Timing]()
    records.reserveCapacity(rounds * pairs.count)
    for round in -5..<rounds {
        try autoreleasepool {
            for (index, pair) in pairs.enumerated() {
                let first = !(index + round).isMultiple(of: 2)
                let check = pair.phase == "parser" || pair.phase == "lexer" ? nil : pair.units
                let a = try measure(first ? pair.candidate : pair.original, checking: check)
                let b = try measure(first ? pair.original : pair.candidate, checking: check)
                if round >= 0 {
                    records.append(Timing(round: round, index: index, swiftFirst: first,
                        reference: first ? b : a, candidate: first ? a : b))
                }
            }
        }
    }
    print("round,phase,id,group,bytes,units,first,original_ns,swift_ns")
    for r in records {
        let pair = pairs[r.index]
        let s = pair.sample
        print("\(r.round),\(pair.phase),\(s.id),\(s.group),\(s.source.utf8.count),\(pair.units),"
            + "\(r.swiftFirst ? "swift" : "original"),\(r.reference),\(r.candidate)")
    }
}

do {
    try run()
} catch {
    FileHandle.standardError.write(Data("Measurement aborted: \(error)\n".utf8))
    exit(1)
}
