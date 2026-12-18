import CryptoKit
import Foundation
import SourceHighlights

struct Input: Decodable {
    let id, language, sha256: String
    let size: Int
    let source: String?
}

struct Sample {
    let id, group, language, text: String
    let count: Int
}

struct Row {
    let round, item: Int
    let direct, kit: UInt64
}

@inline(never)
func time(_ expected: Int, _ body: () throws -> [NamedHighlight]) throws -> UInt64 {
    let start = DispatchTime.now().uptimeNanoseconds
    let n = try body().count
    let elapsed = DispatchTime.now().uptimeNanoseconds - start
    guard n == expected else { throw ProbeError.invalidRecord }
    return elapsed
}

func measure(_ inputs: URL, rounds: Int) throws {
    let kit = try KitHost(directory: inputs)
    let native = SourceHighlighter()
    @inline(never)
    func direct(_ text: String, _ language: String) throws -> [NamedHighlight] {
        var spans = [NamedHighlight]()
        try native.appendNamed(text, language: language, to: &spans)
        return spans
    }
    let manifest = try Data(contentsOf: inputs.appendingPathComponent("manifest.json"))
    guard sha256(manifest) == "fbda49855f48fe7896f8d6dfb8c6c2252c7e745ba9f1d57f4a1428b31a119f27"
    else { throw ProbeError.invalidInput }
    let files = try Data(contentsOf: inputs.appendingPathComponent("files.json"))
    let entries = try JSONDecoder().decode([Input].self, from: manifest)
    let provided = try JSONDecoder().decode([Input].self, from: files)
    guard entries.count == 45 && entries.count == provided.count else { throw ProbeError.invalidInput }
    var samples = [Sample]()
    for (entry, file) in zip(entries, provided) {
        guard let source = file.source, source.utf8.count == entry.size,
              sha256(Data(source.utf8)) == entry.sha256 else { throw ProbeError.invalidInput }
        let language = entry.language
        for percent in [25, 80, 100] {
            let scalars = source.unicodeScalars
            let text = percent == 100 ? source : String(scalars.prefix(scalars.count * percent / 100))
            let id = percent == 100 ? entry.id : "\(entry.id)-\(percent)"
            let expected = try direct(text, language)
            let result = try kit.highlight(text, language: language)
            guard expected == result, percent < 100 || !result.isEmpty else { throw ProbeError.mismatch(id) }
            samples.append(Sample(id: id, group: percent < 100 ? "partial" : "files",
                                  language: language, text: text, count: expected.count))
        }
    }
    var rows = [Row]()
    rows.reserveCapacity(rounds * samples.count)
    for round in -4..<rounds {
        for (i, s) in samples.enumerated() {
            let a = { try time(s.count) { try direct(s.text, s.language) } }
            let b = { try time(s.count) { try kit.highlight(s.text, language: s.language) } }
            let left, right: UInt64
            if (round + i).isMultiple(of: 2) {
                left = try a()
                right = try b()
            } else {
                right = try b()
                left = try a()
            }
            if round >= 0 { rows.append(Row(round: round, item: i, direct: left, kit: right)) }
        }
    }
    print("round,id,group,language,bytes,units,order,v2_ns,wasmkit_ns")
    for r in rows {
        let s = samples[r.item]
        let order = (r.round + r.item).isMultiple(of: 2) ? "2k" : "k2"
        let prefix = "\(r.round),\(s.id),\(s.group),\(s.language),\(s.text.utf8.count),\(s.count)"
        print(prefix + ",\(order),\(r.direct),\(r.kit)")
    }
}

do {
    let args = CommandLine.arguments
    guard args.count == 3, let rounds = Int(args[2]), rounds.isMultiple(of: 2), (0...1000).contains(rounds)
    else { throw ProbeError.invalidInput }
    try measure(URL(fileURLWithPath: args[1]), rounds: rounds)
} catch {
    FileHandle.standardError.write(Data("WasmKit probe aborted. \(error)\n".utf8))
    exit(1)
}
