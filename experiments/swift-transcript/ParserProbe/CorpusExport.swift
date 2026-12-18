import Foundation

@main
enum CorpusExport {
    static func main() throws {
        let encoder = JSONEncoder()
        for sample in Corpus.samples where sample.language == nil {
            let fields = ["id": sample.id, "group": sample.group, "markdown": sample.source]
            print(String(decoding: try encoder.encode(fields), as: UTF8.self))
        }
    }
}
