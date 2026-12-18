import Corpus
import CryptoKit
import Foundation

struct Fixture {
    let id, group, language, text: String
    let markdown: Bool
}

struct SourceFile: Decodable {
    let id, language, path, sha256: String
    let size: Int
    let source: String?
}

private func hex<D: Digest>(_ bytes: D) -> String {
    bytes.map { String(format: "%02x", $0) }.joined()
}

func fixtures(_ inputs: URL) throws -> [Fixture] {
    var result = [Fixture]()
    var hash = SHA256()
    for s in Corpus.samples {
        for field in [s.id, s.group, s.language ?? "", s.source] {
            hash.update(data: Data("\(field.utf8.count):".utf8))
            hash.update(data: Data(field.utf8))
        }
        result.append(Fixture(id: s.id, group: s.group, language: s.language ?? "", text: s.source,
                              markdown: s.language == nil))
    }
    guard hex(hash.finalize()) == "dc4d1a699b2c6ec2e97126f84408d7f6ee31331f44a7b7eaeff7a64bb15e4cb4"
    else { throw CheckError.badInputs }
    let manifest = try Data(contentsOf: inputs.appendingPathComponent("manifest.json"))
    let files = try Data(contentsOf: inputs.appendingPathComponent("files.json"))
    let entries = try JSONDecoder().decode([SourceFile].self, from: manifest)
    let provided = try JSONDecoder().decode([SourceFile].self, from: files)
    guard hex(SHA256.hash(data: manifest)) == "fbda49855f48fe7896f8d6dfb8c6c2252c7e745ba9f1d57f4a1428b31a119f27",
          provided.count == entries.count, entries.count == 45 else { throw CheckError.badInputs }
    for (entry, file) in zip(entries, provided) {
        guard let text = file.source, text.utf8.count == entry.size,
              hex(SHA256.hash(data: Data(text.utf8))) == entry.sha256 else { throw CheckError.badInputs }
        for percent in [25, 80, 100] {
            let scalars = text.unicodeScalars
            let part = percent == 100 ? text : String(scalars.prefix(scalars.count * percent / 100))
            let id = percent == 100 ? entry.id : "\(entry.id)-\(percent)"
            result.append(Fixture(id: id, group: percent == 100 ? "files" : "partial",
                                  language: entry.language, text: part, markdown: false))
        }
        // An open fence longer than any internal backtick run. No suffix
        // or newline is added to the source before display parsing.
        let maxTicks = text.utf8.split(whereSeparator: { $0 != 96 }).map(\.count).max() ?? 0
        let fence = String(repeating: "`", count: max(3, maxTicks + 1))
        result.append(Fixture(id: "md-" + entry.id, group: "files", language: entry.language,
                              text: "## Source\n\n" + fence + entry.language + "\n" + text, markdown: true))
    }
    return result
}
