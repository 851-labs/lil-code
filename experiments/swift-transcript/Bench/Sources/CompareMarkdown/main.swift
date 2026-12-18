import Corpus
import DisplayChecks
import Foundation
import MarkdownBlocks
import SwiftMarkdown

struct Example: Decodable {
    var suite: String
    var section: String
    var example: Int
    var markdown: String
}

struct Result: Encodable {
    var total = 0
    var matched = 0
    var reasons = [String: Int]()
    var failures = [String]()
}

struct Verifier {
    var report = [String: Result]()
    let debug: Bool

    mutating func check(_ source: String, _ suite: String, _ id: String) {
        let a = MarkdownBlocks.MarkdownParser.parse(source)
        let b = SwiftMarkdown.MarkdownParser.parse(source)
        report[suite, default: Result()].total += 1
        let error = hasValidRanges(b) ? difference(a, b) : "invalid-range"
        guard let error else {
            report[suite]!.matched += 1
            return
        }
        report[suite]!.reasons[error, default: 0] += 1
        if report[suite]!.failures.count < 50 { report[suite]!.failures.append(id) }
        if debug {
            let details = "\(suite) \(id) \(error) \(source.debugDescription)\n\(a)\n\(b)\n"
            FileHandle.standardError.write(Data(details.utf8))
        }
    }
}

var verifier = Verifier(debug: CommandLine.arguments.contains("--debug"))
let decoder = JSONDecoder()
var seen = Set<Data>()
while let line = readLine() {
    let row = try decoder.decode(Example.self, from: Data(line.utf8))
    let name = String(row.example)
    verifier.check(row.markdown, row.suite, name)
    if row.suite == "gfm" && row.section.contains("extension") {
        verifier.check(row.markdown, "gfm-extensions", name)
    }
    if ["cm", "gfm"].contains(row.suite), seen.insert(Data(row.markdown.utf8)).inserted {
        let scalars = row.markdown.unicodeScalars
        for (i, end) in scalars.indices.dropFirst().enumerated() {
            verifier.check(String(scalars[..<end]), "prefix", "\(row.suite)-\(name)-\(i + 1)")
        }
    }
}
for sample in Corpus.samples where sample.language == nil {
    verifier.check(sample.source, "corpus", sample.id)
}
let encoder = JSONEncoder()
encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
print(String(decoding: try encoder.encode(verifier.report), as: UTF8.self))
